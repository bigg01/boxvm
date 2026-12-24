//! `boxvm tui`: the sandboxes, their rules and connections in a terminal.
//!
//! Like the web UI it runs the CLI for everything, so that a slow image pull or
//! cluster never blocks the screen.

use crate::host::{Host, Provider};
use crate::ops::Ops;
use crate::place::Place;
use crate::profile::Info;
use anyhow::{ensure, Result};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use serde_json::Value;
use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ACCENT: Color = Color::Green;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Focus {
    Sandboxes,
    Rules,
    Connections,
}

#[derive(Clone, PartialEq, Debug)]
enum Ask {
    Create,
    Allow,
    Deny,
    Idle,
    Size,
    Fork,
    Rename,
    Snapshot,
    Plugin,
    Delete,
    AddMachine,
    DeleteMachine,
}

enum Msg {
    Machines(Vec<Value>),
    /// The place these are from, and the sandboxes there.
    List(String, Result<Vec<Value>, String>),
    /// Place, sandbox, connections.
    Log(String, String, Vec<Value>),
    Done(String, Result<(), String>),
}

/// What a key press asks the outside world to do.
#[derive(PartialEq, Debug)]
enum Do {
    Nothing,
    Quit,
    /// Hand the terminal over to this command.
    Foreground(Vec<String>),
    /// Run it behind the screen, with a description.
    Background(String, Vec<String>),
    /// Show the sandboxes of this machine; empty is where we started.
    Use(String),
    /// Ask for the machines again.
    Machines,
}

struct App {
    sandboxes: Vec<Value>,
    log: Vec<Value>,
    /// Which sandbox `log` belongs to.
    log_of: String,
    selected: String,
    focus: Focus,
    rule: usize,
    conn: usize,
    ask: Option<(Ask, String)>,
    templates: Vec<Info>,
    /// Template of the new sandbox; 0 is none.
    template: usize,
    status: Option<(String, bool)>,
    busy: Vec<String>,
    help: bool,
    loaded: bool,
    /// The machine whose sandboxes are shown; empty is where we started.
    place: String,
    /// What to call that starting point.
    home: String,
    /// The list of machines is open, with this row selected; row 0 is `home`.
    picker: Option<usize>,
    machines: Vec<Value>,
    providers: Vec<Provider>,
    /// 0 is a machine the user already has.
    provider: usize,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn size(b: &Value) -> String {
    match b["memory_mib"].as_u64().unwrap_or(0) {
        m if m > 0 && m % 1024 == 0 => format!("{}G", m / 1024),
        m => format!("{m}M"),
    }
}

/// Names in the log come from the guest: never print control characters.
fn clean(t: &str) -> String {
    t.escape_debug().to_string()
}

fn step(i: usize, len: usize, down: bool) -> usize {
    if down { (i + 1).min(len.saturating_sub(1)) } else { i.saturating_sub(1) }
}

impl App {
    fn new() -> App {
        App { sandboxes: vec![], log: vec![], log_of: String::new(), selected: String::new(), focus: Focus::Sandboxes, rule: 0, conn: 0,
            ask: None, templates: vec![], template: 0, status: None, busy: vec![], help: false, loaded: false,
            place: String::new(), home: "This machine".into(), picker: None, machines: vec![], providers: vec![], provider: 0 }
    }

    fn index(&self) -> Option<usize> {
        self.sandboxes.iter().position(|b| s(b, "name") == self.selected)
    }

    fn current(&self) -> Option<&Value> {
        self.index().map(|i| &self.sandboxes[i])
    }

    fn select(&mut self, i: usize) {
        self.selected = self.sandboxes.get(i).map(|b| s(b, "name").to_string()).unwrap_or_default();
        (self.rule, self.conn) = (0, 0);
    }

    /// (is an allow rule, rule)
    fn rules(&self) -> Vec<(bool, String)> {
        let Some(b) = self.current() else { return vec![] };
        let get = |k: &str| b["network"][k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>();
        get("deny").into_iter().map(|r| (false, r)).chain(get("allow").into_iter().map(|r| (true, r))).collect()
    }

    /// Newest first; the same destination and verdict only once, with a count.
    fn connections(&self) -> Vec<(usize, &Value)> {
        let mut v: Vec<(usize, &Value)> = vec![];
        if self.log_of != self.selected {
            return v;
        }
        for e in self.log.iter().rev() {
            match v.iter_mut().find(|(_, x)| x["host"] == e["host"] && x["port"] == e["port"] && x["verdict"] == e["verdict"]) {
                Some((n, _)) => *n += 1,
                None => v.push((1, e)),
            }
        }
        v
    }

    fn receive(&mut self, m: Msg) {
        match m {
            Msg::Machines(v) => {
                self.machines = v;
                self.picker = self.picker.map(|i| i.min(self.machines.len()));
            }
            // Late answers from the place we just left.
            Msg::List(at, _) | Msg::Log(at, ..) if at != self.place => {}
            Msg::List(_, Ok(v)) => {
                let old = self.index().unwrap_or(0);
                self.sandboxes = v;
                self.loaded = true;
                if self.current().is_none() {
                    self.select(old.min(self.sandboxes.len().saturating_sub(1)));
                }
            }
            Msg::List(_, Err(e)) => self.status = Some((e, true)),
            Msg::Log(_, name, v) => (self.log_of, self.log) = (name, v),
            Msg::Done(what, r) => {
                self.busy.retain(|b| *b != what);
                self.status = Some(match r {
                    Ok(()) => (format!("{what}: done"), false),
                    Err(e) => (format!("{what}: {e}"), true),
                });
            }
        }
        self.rule = self.rule.min(self.rules().len().saturating_sub(1));
        self.conn = self.conn.min(self.connections().len().saturating_sub(1));
    }

    fn net(&self, verb: &str, rule: &str) -> Do {
        let n = &self.selected;
        Do::Background(format!("{verb} {rule} on {n}"), ["net", n, verb, "--", rule].map(String::from).to_vec())
    }

    fn key(&mut self, k: KeyEvent) -> Do {
        if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
            return Do::Quit;
        }
        if self.help {
            self.help = false;
            return Do::Nothing;
        }
        if let Some((ask, text)) = &mut self.ask {
            match k.code {
                KeyCode::Esc => self.ask = None,
                KeyCode::Char(c) if *ask == Ask::Delete => {
                    self.ask = None;
                    if c == 'y' {
                        let n = self.selected.clone();
                        return Do::Background(format!("delete {n}"), vec!["rm".into(), "-f".into(), n]);
                    }
                }
                KeyCode::Char(c) if *ask == Ask::DeleteMachine => {
                    self.ask = None;
                    if let (true, Some(m)) = (c == 'y', self.machine()) {
                        let n = s(m, "name").to_string();
                        return Do::Background(format!("delete machine {n}"), ["host", "rm", "--yes", &n].map(String::from).to_vec());
                    }
                }
                KeyCode::Tab | KeyCode::Down if *ask == Ask::AddMachine => self.provider = (self.provider + 1) % (self.providers.len() + 1),
                KeyCode::BackTab | KeyCode::Up if *ask == Ask::AddMachine => self.provider = (self.provider + self.providers.len()) % (self.providers.len() + 1),
                KeyCode::Tab | KeyCode::Down if *ask == Ask::Create => self.template = (self.template + 1) % (self.templates.len() + 1),
                KeyCode::BackTab | KeyCode::Up if *ask == Ask::Create => self.template = (self.template + self.templates.len()) % (self.templates.len() + 1),
                KeyCode::Backspace => { text.pop(); }
                KeyCode::Char(c) => text.push(c),
                KeyCode::Enter if !matches!(ask, Ask::Delete | Ask::DeleteMachine) => {
                    let (ask, text) = self.ask.take().unwrap();
                    return self.answer(ask, text.trim());
                }
                _ => {}
            }
            return Do::Nothing;
        }
        self.status = None;
        if let Some(i) = self.picker {
            return self.picker_key(k.code, i);
        }
        let n = self.selected.clone();
        let have = self.current().is_some();
        let running = self.current().is_some_and(|b| s(b, "status") == "running");
        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => return Do::Quit,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Tab | KeyCode::Right => self.focus = match self.focus {
                Focus::Sandboxes => Focus::Rules,
                Focus::Rules => Focus::Connections,
                Focus::Connections => Focus::Sandboxes,
            },
            KeyCode::BackTab | KeyCode::Left => self.focus = match self.focus {
                Focus::Sandboxes => Focus::Connections,
                Focus::Rules => Focus::Sandboxes,
                Focus::Connections => Focus::Rules,
            },
            KeyCode::Down | KeyCode::Up | KeyCode::Char('j' | 'k') => {
                let down = matches!(k.code, KeyCode::Down | KeyCode::Char('j'));
                match self.focus {
                    Focus::Sandboxes => self.select(step(self.index().unwrap_or(0), self.sandboxes.len(), down)),
                    Focus::Rules => self.rule = step(self.rule, self.rules().len(), down),
                    Focus::Connections => self.conn = step(self.conn, self.connections().len(), down),
                }
            }
            KeyCode::Char('m') => {
                self.picker = Some(self.machines.iter().position(|m| s(m, "name") == self.place).map_or(0, |i| i + 1));
                return Do::Machines;
            }
            KeyCode::Char('n') => (self.ask, self.template) = (Some((Ask::Create, String::new())), 0),
            _ if !have => {}
            KeyCode::Enter => return Do::Foreground(vec!["shell".into(), n]),
            KeyCode::Char('e') => return Do::Foreground(vec!["code".into(), n]),
            KeyCode::Char('s') => {
                let verb = if running { "stop" } else { "start" };
                return Do::Background(format!("{verb} {n}"), vec![verb.into(), n]);
            }
            KeyCode::Char('i') => self.ask = Some((Ask::Idle, String::new())),
            // Starts with the present size, to change one of the two.
            KeyCode::Char('c') => {
                let text = self.current().map(|b| format!("{} {}", b["cpus"], size(b))).unwrap_or_default();
                self.ask = Some((Ask::Size, text));
            }
            KeyCode::Char('D') => self.ask = Some((Ask::Delete, String::new())),
            KeyCode::Char('f') => self.ask = Some((Ask::Fork, format!("{n}-copy"))),
            KeyCode::Char('r') => self.ask = Some((Ask::Rename, n)),
            KeyCode::Char('o') => self.ask = Some((Ask::Snapshot, String::new())),
            KeyCode::Char('p') => self.ask = Some((Ask::Plugin, String::new())),
            KeyCode::Char('t') => {
                let to = if self.current().is_some_and(|b| b["network"]["default"] == "allow") { "deny" } else { "allow" };
                return Do::Background(format!("{to} by default on {n}"), ["net", &n, "default", to].map(String::from).to_vec());
            }
            // On a connection, take its host as a starting point.
            KeyCode::Char(c @ ('a' | 'd')) => {
                let text = match (self.focus, self.connections().get(self.conn)) {
                    (Focus::Connections, Some((_, e))) => format!("{}:{}", s(e, "host"), e["port"]),
                    _ => String::new(),
                };
                self.ask = Some((if c == 'a' { Ask::Allow } else { Ask::Deny }, text));
            }
            KeyCode::Char('x') | KeyCode::Delete if self.focus == Focus::Rules => {
                if let Some((_, r)) = self.rules().get(self.rule) {
                    return self.net("remove", r);
                }
            }
            _ => {}
        }
        Do::Nothing
    }

    /// The machine selected in the list; None for the starting point.
    fn machine(&self) -> Option<&Value> {
        self.machines.get(self.picker?.checked_sub(1)?)
    }

    fn picker_key(&mut self, k: KeyCode, i: usize) -> Do {
        let m = self.machine().map(|m| (s(m, "name").to_string(), s(m, "state").to_string(), s(m, "status") == "running", m["provider"].is_string()));
        match (k, m) {
            (KeyCode::Esc | KeyCode::Char('m' | 'q'), _) => self.picker = None,
            (KeyCode::Down | KeyCode::Up | KeyCode::Char('j' | 'k'), _) => self.picker = Some(step(i, self.machines.len() + 1, matches!(k, KeyCode::Down | KeyCode::Char('j')))),
            (KeyCode::Char('n'), _) => (self.ask, self.provider) = (Some((Ask::AddMachine, String::new())), 0),
            (KeyCode::Enter, None) => return self.go(String::new()),
            (KeyCode::Enter, Some((n, state, ..))) if state == "ready" => return self.go(n),
            (KeyCode::Char('s'), Some((n, state, on, true))) if state == "ready" => {
                let verb = if on { "stop" } else { "start" };
                return Do::Background(format!("{verb} machine {n}"), vec!["host".into(), verb.into(), n]);
            }
            (KeyCode::Char('r'), Some((n, ..))) => return Do::Background(format!("set up machine {n}"), vec!["host".into(), "setup".into(), n]),
            (KeyCode::Char('D'), Some(_)) => self.ask = Some((Ask::DeleteMachine, String::new())),
            _ => {}
        }
        Do::Nothing
    }

    fn go(&mut self, place: String) -> Do {
        self.picker = None;
        if place == self.place {
            return Do::Nothing;
        }
        self.place = place.clone();
        (self.sandboxes, self.log, self.loaded) = (vec![], vec![], false);
        self.select(0);
        Do::Use(place)
    }

    fn chosen_provider(&self) -> Option<&Provider> {
        self.providers.get(self.provider.checked_sub(1)?)
    }

    fn chosen(&self) -> Option<&Info> {
        self.templates.get(self.template.checked_sub(1)?)
    }

    fn answer(&mut self, ask: Ask, text: &str) -> Do {
        let words: Vec<String> = text.split_whitespace().map(String::from).collect();
        if words.is_empty() {
            return Do::Nothing;
        }
        match ask {
            // The options of `boxvm create`. No shell is involved.
            Ask::Create => {
                self.selected = words[0].clone();
                let mut a = vec!["create".to_string(), "--no-config".into()];
                a.extend(self.chosen().map(|t| format!("--profile={}", t.name)));
                Do::Background(format!("create {}", words[0]), [a, words].concat())
            }
            Ask::Allow => self.net("allow", text),
            Ask::Deny => self.net("deny", text),
            Ask::Idle => Do::Background(format!("idle timeout {text} for {}", self.selected), ["idle", "--", &self.selected, text].map(String::from).to_vec()),
            Ask::Fork | Ask::Rename => {
                let (verb, n) = (if ask == Ask::Fork { "fork" } else { "rename" }, self.selected.clone());
                let mut a = vec![verb.to_string()];
                a.extend((ask == Ask::Fork && words[1..].contains(&"restart".to_string())).then(|| "--restart".to_string()));
                self.selected = words[0].clone();
                Do::Background(format!("{verb} {n} as {}", words[0]), [a, vec!["--".into(), n, words[0].clone()]].concat())
            }
            Ask::Snapshot | Ask::Plugin => {
                let (command, verbs): (_, &[&str]) = if ask == Ask::Snapshot { ("snapshot", &["create", "restore", "rm"]) } else { ("mcps", &["allow", "remove"]) };
                let restart = ask == Ask::Snapshot && words.get(2).is_some_and(|w| w == "restart");
                if words.len() != 2 + usize::from(restart) || !verbs.contains(&words[0].as_str()) {
                    self.status = Some((format!("write {} and a name", verbs.join(", ")), true));
                    return Do::Nothing;
                }
                let mut a = vec![command.to_string(), self.selected.clone(), words[0].clone()];
                a.extend(restart.then(|| "--restart".to_string()));
                Do::Background(format!("{} {} on {}", words[0], words[1], self.selected), [a, vec!["--".into(), words[1].clone()]].concat())
            }
            Ask::Size => {
                let n = &self.selected;
                let (restart, rest): (Vec<&String>, Vec<&String>) = words.iter().partition(|w| *w == "restart");
                let [cpus, memory] = rest[..] else {
                    self.status = Some(("give the CPUs and the memory, such as: 4 8G".into(), true));
                    return Do::Nothing;
                };
                let mut a = vec!["resize".to_string(), format!("--cpus={cpus}"), format!("--memory={memory}")];
                a.extend((!restart.is_empty()).then(|| "--restart".to_string()));
                Do::Background(format!("change {n} to {cpus} CPUs and {memory}"), [a, vec!["--".into(), n.clone()]].concat())
            }
            // In the foreground: it asks before it costs money, and shows its progress.
            Ask::AddMachine => {
                let mut a = vec!["host".to_string()];
                match self.chosen_provider() {
                    Some(p) => a.extend(["create".into(), format!("--provider={}", p.name)]),
                    None => a.push("add".into()),
                }
                Do::Foreground([a, words].concat())
            }
            Ask::Delete | Ask::DeleteMachine => Do::Nothing,
        }
    }

    // ---- Drawing ----

    fn draw(&self, f: &mut Frame) {
        let [main, bottom] = Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).areas(f.area());
        let [left, right] = Layout::horizontal([Constraint::Percentage(34), Constraint::Percentage(66)]).areas(main);
        self.draw_list(f, left);
        match self.current() {
            Some(b) => self.draw_details(f, right, b),
            None => {
                let text = if self.loaded { "No sandboxes yet. Press n to create one." } else { "Loading..." };
                f.render_widget(Paragraph::new(text).block(Block::new().borders(Borders::ALL).border_style(Style::new().dark_gray())), right);
            }
        }
        let status = if let Some(b) = self.busy.last() {
            Line::from(format!(" {b}...")).yellow()
        } else {
            match &self.status {
                Some((t, bad)) => Line::styled(format!(" {}", clean(t)), if *bad { Color::Red } else { ACCENT }),
                None => Line::default(),
            }
        };
        let keys = match self.focus {
            Focus::Sandboxes => " enter shell   e editor   s start/stop   n new   c size   D delete   m machines   tab next   ? help   q quit",
            Focus::Rules => " a allow   d deny   x remove rule   tab next pane   ? help   q quit",
            Focus::Connections => " a allow this   d deny this   tab next pane   ? help   q quit",
        };
        f.render_widget(Paragraph::new(vec![status, Line::from(keys).dark_gray()]), bottom);
        if let Some(i) = self.picker {
            self.draw_machines(f, i);
        }
        if let Some((ask, text)) = &self.ask {
            self.draw_ask(f, ask, text);
        }
        if self.help {
            let rows = ["enter   open a shell (starts the sandbox)", "e       open in VS Code or VSCodium", "s       start or stop", "c       change CPUs and memory", "i       change after how long without activity it stops", "n       create a sandbox", "f / r   copy with its disk, or rename", "o       snapshots of the disk: create, restore, delete", "p       allow or remove an MCP plugin", "t       switch what happens when no rule matches",
                "D       delete the sandbox and its disk", "a / d   allow or deny a host; on a connection, that one", "x       remove the selected rule", "m       remote machines: use, create, start, stop, delete",
                "tab     next pane        up/down, j/k   move", "q       quit; sandboxes keep running"];
            popup(f, " Keys ", rows.iter().map(|r| Line::from(*r)).collect());
        }
    }

    fn block(&self, title: String, focus: Focus) -> Block<'static> {
        let on = self.focus == focus;
        Block::new().borders(Borders::ALL).title(format!(" {title} "))
            .border_style(if on { Style::new().fg(ACCENT) } else { Style::new().dark_gray() })
    }

    fn list(&self, f: &mut Frame, area: Rect, items: Vec<ListItem>, i: usize, focus: Focus, title: String) {
        let hl = if self.focus == focus { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new().bold() };
        let mut st = ListState::default().with_selected((!items.is_empty() && (self.focus == focus || focus == Focus::Sandboxes)).then_some(i));
        f.render_stateful_widget(List::new(items).block(self.block(title, focus)).highlight_style(hl), area, &mut st);
    }

    fn draw_list(&self, f: &mut Frame, area: Rect) {
        let items = self.sandboxes.iter().map(|b| {
            let up = s(b, "status") == "running";
            let image = s(b, "image").rsplit('/').next().unwrap_or("");
            ListItem::new(Line::from(vec![Span::styled(if up { " ● " } else { " ○ " }, if up { ACCENT } else { Color::DarkGray }),
                Span::raw(clean(s(b, "name"))), Span::raw("  "), Span::styled(clean(image), Color::DarkGray)]))
        }).collect();
        self.list(f, area, items, self.index().unwrap_or(0), Focus::Sandboxes, format!("Sandboxes on {}", if self.place.is_empty() { &self.home } else { &self.place }));
    }

    fn draw_details(&self, f: &mut Frame, area: Rect, b: &Value) {
        let mounts: Vec<_> = b["mounts"].as_array().into_iter().flatten().collect();
        let ports: Vec<String> = b["ports"].as_array().into_iter().flatten().map(|p| format!("{} → {}", p["host"], p["guest"])).collect();
        let mut info = vec![Line::from(format!(" {}, {} CPUs, {} memory, idle timeout {}", s(b, "status"), b["cpus"], size(b), s(b, "idle_timeout"))), Line::from(format!(" {}", clean(s(b, "image"))))];
        if !ports.is_empty() {
            info.push(Line::from(format!(" ports {}", ports.join(", "))));
        }
        let plugins: Vec<String> = b["mcp"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).map(clean).collect();
        if !plugins.is_empty() {
            info.push(Line::from(format!(" plugins {}", plugins.join(", "))));
        }
        for m in &mounts {
            info.push(Line::from(format!(" {} → {}{}", clean(s(m, "source")), clean(s(m, "target")), if m["read_only"] == true { " (read-only)" } else { "" })));
        }
        let rules = self.rules();
        let [top, mid, low] = Layout::vertical([Constraint::Length(info.len() as u16 + 2), Constraint::Length((rules.len() as u16 + 2).clamp(3, 9)), Constraint::Min(3)]).areas(area);
        f.render_widget(Paragraph::new(info).block(Block::new().borders(Borders::ALL).title(format!(" {} ", clean(s(b, "name")))).border_style(Style::new().dark_gray())), top);
        let items = rules.iter().map(|(allow, r)| ListItem::new(Line::from(vec![
            Span::styled(if *allow { " allow " } else { " deny  " }, if *allow { ACCENT } else { Color::Red }), Span::raw(clean(r))]))).collect();
        self.list(f, mid, items, self.rule, Focus::Rules, format!("Network, otherwise {}", s(&b["network"], "default")));
        let items = self.connections().iter().map(|(n, e)| {
            let ok = s(e, "verdict") == "allow";
            let time = s(e, "time").get(11..19).unwrap_or("");
            ListItem::new(Line::from(vec![Span::styled(if ok { " ok      " } else { " denied  " }, if ok { ACCENT } else { Color::Red }), Span::raw(format!("{}:{}", clean(s(e, "host")), e["port"])),
                Span::styled(format!("  {time}{}  {}", if *n > 1 { format!(" ×{n}") } else { String::new() }, clean(s(e, "reason"))), Color::DarkGray)]))
        }).collect();
        self.list(f, low, items, self.conn, Focus::Connections, "Connections, UTC".into());
    }

    fn draw_machines(&self, f: &mut Frame, i: usize) {
        let row = |n: usize, name: &str, about: String| {
            let l = Line::from(vec![Span::raw(format!(" {:<18}", clean(name))), Span::styled(clean(&about), Color::DarkGray)]);
            if n == i { l.add_modifier(Modifier::REVERSED) } else { l }
        };
        let mut lines = vec![row(0, &self.home, String::new())];
        for (n, m) in self.machines.iter().enumerate() {
            let about = [s(m, "status"), s(m, "provider"), s(m, "address"), s(m, "message")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ");
            lines.push(row(n + 1, s(m, "name"), about));
        }
        lines.extend([Line::default(), Line::from("enter use   n add   s start/stop   r repair or update   D delete   esc close").dark_gray()]);
        popup(f, " Machines ", lines);
    }

    fn draw_ask(&self, f: &mut Frame, ask: &Ask, text: &str) {
        let input = Line::from(vec![Span::raw("> "), Span::raw(clean(text)), Span::raw("█").fg(ACCENT)]);
        let hint = |t: &'static str| Line::from(t).dark_gray();
        match ask {
            Ask::Create => {
                let (name, about) = match self.chosen() {
                    Some(t) => (t.name.as_str(), vec![clean(&t.description), format!("image {}", clean(&t.image)), format!("network {}", if t.allow.is_empty() { "none".into() } else { clean(&t.allow.join(" ")) })]),
                    None => ("none", vec!["for example: dev -i python:3.13 --cpus 4 -m 4G -a @pypi".into()]),
                };
                let mut lines = vec![Line::from(vec![Span::raw("template "), Span::raw(format!("‹ {name} ›")).fg(ACCENT)])];
                lines.extend(about.into_iter().map(|l| Line::from(l).dark_gray()));
                lines.extend([Line::default(), input, Line::default(), hint("tab template   enter create   esc cancel")]);
                popup(f, " New sandbox: name and options ", lines)
            }
            Ask::Allow | Ask::Deny => popup(f, if *ask == Ask::Allow { " Allow " } else { " Deny " }, vec![input, Line::default(), hint("host[:port], *.domain, IP, CIDR or a @preset"), hint("enter apply   esc cancel")]),
            Ask::AddMachine => {
                let (name, about) = match self.chosen_provider() {
                    Some(p) => {
                        let mut v = vec![p.note.clone()];
                        v.extend(p.missing().map(|m| format!("not usable yet: {m}")));
                        v.extend(p.options.iter().map(|(k, d, h)| format!("-o {k}={d}  {h}")));
                        v.push("for example: build-1".to_string() + &p.options.iter().find(|o| !o.1.is_empty()).map(|o| format!(" -o {}={}", o.0, o.1)).unwrap_or_default());
                        (p.title.as_str(), v)
                    }
                    None => ("a machine I already have", vec!["Linux with KVM, reachable with ssh; for example: build-1 root@203.0.113.7".into()]),
                };
                let mut lines = vec![Line::from(vec![Span::raw("where "), Span::raw(format!("‹ {name} ›")).fg(ACCENT)])];
                lines.extend(about.into_iter().map(|l| Line::from(clean(&l)).dark_gray()));
                lines.extend([Line::default(), input, Line::default(), hint("tab where   enter continue   esc cancel")]);
                popup(f, " Add a machine: name and options ", lines)
            }
            Ask::Fork => popup(f, " Copy with its disk ", vec![input, Line::default(), hint("the name of the copy; it gets no published ports"), hint("If it is running, add the word restart. That ends its programs."), hint("enter copy   esc cancel")]),
            Ask::Rename => popup(f, " New name ", vec![input, Line::default(), hint("the sandbox has to be stopped"), hint("enter rename   esc cancel")]),
            Ask::Snapshot => popup(f, " Snapshots of the disk ", vec![input, Line::default(), hint("create NAME, restore NAME or rm NAME"), hint("Restoring loses what the disk has now."), hint("If it is running, add the word restart. That ends its programs."), hint("enter apply   esc cancel")]),
            Ask::Plugin => popup(f, " MCP plugins ", vec![input, Line::default(), hint("allow NAME or remove NAME"), hint("enter apply   esc cancel")]),
            Ask::Idle => popup(f, " Stop after this long without activity ", vec![input, Line::default(), hint("such as 30m or 2h, or never"), hint("enter apply   esc cancel")]),
            Ask::Size => {
                let on = self.current().is_some_and(|b| s(b, "status") == "running");
                let about = if on { "It is running, and changes when it starts again. Add the word restart to do that now; it ends its programs." } else { "Applies when it starts." };
                popup(f, " CPUs and memory ", vec![input, Line::default(), hint("such as 4 8G"), hint(about), hint("enter apply   esc cancel")])
            }
            Ask::DeleteMachine => {
                let m = self.machine().cloned().unwrap_or_default();
                let what = if m["provider"].is_string() { "Delete it at the provider, with all its sandboxes?" } else { "Forget it? The machine and its sandboxes stay." };
                popup(f, &format!(" {} ", clean(s(&m, "name"))), vec![Line::from(what), Line::default(), hint("y yes   any other key cancel")])
            }
            Ask::Delete => popup(f, " Delete ", vec![Line::from(format!("Delete {} and its disk? Shared directories stay.", self.selected)), Line::default(), hint("y delete   any other key cancel")]),
        }
    }
}

fn popup(f: &mut Frame, title: &str, lines: Vec<Line>) {
    let a = f.area();
    let w = 78.min(a.width);
    let rows: usize = lines.iter().map(|l| l.width().div_ceil(w.saturating_sub(2).max(1) as usize).max(1)).sum();
    let h = (rows as u16 + 2).min(a.height);
    let r = Rect::new((a.width - w) / 2, (a.height - h) / 3, w, h);
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::new().borders(Borders::ALL).title(title.to_string()).border_style(Style::new().fg(ACCENT))), r);
}

// ---- Outside world ----

fn run(ops: &Ops, args: &[String]) -> Result<String, String> {
    let o = ops.command(args).and_then(|mut c| Ok(c.stdin(Stdio::null()).output()?)).map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).into());
    }
    let e = String::from_utf8_lossy(&o.stderr);
    Err(e.trim().lines().last().unwrap_or("failed").trim_start_matches("boxvm: ").to_string())
}

fn poll(at: Arc<Mutex<(String, Ops)>>, selected: Arc<Mutex<String>>, wake: Receiver<()>, tx: Sender<Msg>) {
    loop {
        let (place, ops) = at.lock().unwrap().clone();
        let list = run(&ops, &["ls".into(), "--json".into()]).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
        if tx.send(Msg::List(place.clone(), list)).is_err() {
            return;
        }
        let name = selected.lock().unwrap().clone();
        if !name.is_empty() {
            // Fails for a stopped sandbox in a cluster, which has no log to show.
            let t = run(&ops, &["net", &name, "log", "--json", "--last=500"].map(String::from)).unwrap_or_default();
            let _ = tx.send(Msg::Log(place, name, t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()));
        }
        let _ = wake.recv_timeout(Duration::from_millis(if ops.cluster.is_some() { 4000 } else { 1000 }));
        while wake.try_recv().is_ok() {}
    }
}

/// Their state can take seconds to find out, so not on the screen's thread.
fn machines(tx: &Sender<Msg>) {
    let tx = tx.clone();
    std::thread::spawn(move || tx.send(Msg::Machines(crate::host::list_json().unwrap_or_default())));
}

pub fn main(ops: Ops) -> Result<i32> {
    ensure!(crate::client::interactive(), "the TUI needs a terminal");
    let (tx, rx) = channel();
    let (wake_tx, wake_rx) = channel();
    let selected = Arc::new(Mutex::new(String::new()));
    let start = ops.clone();
    let mut ops = ops;
    let at = Arc::new(Mutex::new((String::new(), ops.clone())));
    {
        let (at, selected, tx) = (at.clone(), selected.clone(), tx.clone());
        std::thread::spawn(move || poll(at, selected, wake_rx, tx));
    }
    let mut app = App::new();
    match &start.cluster {
        Some(Place::K8s(_)) => app.home = "Kubernetes".into(),
        // The same as choosing it in the list, so that one can also leave it.
        Some(Place::Host(h)) => {
            app.place = h.name.clone();
            *at.lock().unwrap() = (h.name.clone(), ops.clone());
        }
        None => {}
    }
    let home = Ops { cluster: start.cluster.filter(|p| p.is_k8s()) };
    app.providers = Provider::all().unwrap_or_default();
    app.templates = crate::profile::all().unwrap_or_default();
    let mut term = ratatui::init(); // also restores the terminal on a panic
    let r = (|| -> Result<()> {
        loop {
            while let Ok(m) = rx.try_recv() {
                let done = matches!(m, Msg::Done(..));
                app.receive(m);
                if done {
                    machines(&tx);
                    let _ = wake_tx.send(());
                }
            }
            if *selected.lock().unwrap() != app.selected {
                *selected.lock().unwrap() = app.selected.clone();
                let _ = wake_tx.send(());
            }
            term.draw(|f| app.draw(f))?;
            if !event::poll(Duration::from_millis(100))? {
                continue;
            }
            let Event::Key(k) = event::read()? else { continue };
            if k.kind == KeyEventKind::Release {
                continue;
            }
            match app.key(k) {
                Do::Nothing => {}
                Do::Quit => return Ok(()),
                Do::Use(name) => {
                    let next = if name.is_empty() { Ok(home.clone()) } else { Host::load(&name).map(|h| Ops { cluster: Some(Place::Host(h)) }) };
                    match next {
                        Ok(o) => {
                            ops = o;
                            *at.lock().unwrap() = (name, ops.clone());
                            let _ = wake_tx.send(());
                        }
                        Err(e) => app.status = Some((e.to_string(), true)),
                    }
                }
                Do::Machines => machines(&tx),
                Do::Foreground(args) => {
                    ratatui::restore();
                    let st = ops.command(&args)?.status()?;
                    if ["code", "host"].contains(&args[0].as_str()) && !st.success() {
                        eprintln!("\nPress enter to go back.");
                        let _ = std::io::stdin().read_line(&mut String::new());
                    }
                    term = ratatui::init();
                    machines(&tx);
                    let _ = wake_tx.send(());
                }
                Do::Background(what, args) => {
                    app.busy.push(what.clone());
                    let (ops, tx) = (ops.clone(), tx.clone());
                    std::thread::spawn(move || tx.send(Msg::Done(what, run(&ops, &args).map(drop))));
                }
            }
        }
    })();
    ratatui::restore();
    r.map(|_| 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn press(a: &mut App, keys: &str) -> Do {
        let mut last = Do::Nothing;
        for c in keys.chars() {
            let code = match c { '\n' => KeyCode::Enter, '\t' => KeyCode::Tab, c => KeyCode::Char(c) };
            last = a.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        last
    }

    #[test]
    fn keys_and_screen() {
        let mut a = App::new();
        let sb = |n: &str| json!({"name": n, "status": "running", "image": "x/alpine:3", "cpus": 2, "memory_mib": 512, "mounts": [], "ports": [], "network": {"default": "deny", "allow": ["@npm"], "deny": []}});
        a.receive(Msg::List(String::new(), Ok(vec![sb("one"), sb("two")])));
        assert_eq!(a.selected, "one");
        press(&mut a, "j");
        let e = |h: &str| json!({"host": h, "port": 443, "verdict": "deny", "time": "2026-01-01T10:20:30Z", "reason": "no allow rule matches"});
        a.receive(Msg::Log(String::new(), "two".into(), vec![e("a.com"), e("evil\u{1b}[2J"), e("a.com")]));
        assert_eq!(a.connections().iter().map(|c| c.0).collect::<Vec<_>>(), [2, 1]);

        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        let screen: String = t.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("a.com:443") && screen.contains("×2") && screen.contains("@npm") && !screen.contains('\u{1b}'));

        assert_eq!(press(&mut a, "s"), Do::Background("stop two".into(), vec!["stop".into(), "two".into()]));
        let allow = press(&mut a, "\t\ta\n");
        assert_eq!(allow, Do::Background("allow a.com:443 on two".into(), ["net", "two", "allow", "--", "a.com:443"].map(String::from).to_vec()));
        press(&mut a, "c");
        assert_eq!(a.ask, Some((Ask::Size, "2 512M".into())));
        assert!(matches!(press(&mut a, " restart\n"), Do::Background(_, v) if v == ["resize", "--cpus=2", "--memory=512M", "--restart", "--", "two"]));
        assert_eq!(press(&mut a, "t"), Do::Background("allow by default on two".into(), ["net", "two", "default", "allow"].map(String::from).to_vec()));
        assert!(matches!(press(&mut a, "ocreate a restart\n"), Do::Background(_, v) if v == ["snapshot", "two", "create", "--restart", "--", "a"]));
        assert!(matches!(press(&mut a, "pallow x\n"), Do::Background(_, v) if v == ["mcps", "two", "allow", "--", "x"]));
        assert_eq!(press(&mut a, "ocreate\n"), Do::Nothing);
        assert!(matches!(press(&mut a, "f\n"), Do::Background(_, v) if v == ["fork", "--", "two", "two-copy"]));
        a.selected = "two".into();
        press(&mut a, "c 1");
        assert!(press(&mut a, "\n") == Do::Nothing && a.status.as_ref().unwrap().1);
        assert_eq!(press(&mut a, "Dn"), Do::Nothing);
        assert_eq!(press(&mut a, "Dy"), Do::Background("delete two".into(), ["rm", "-f", "two"].map(String::from).to_vec()));
        assert_eq!(press(&mut a, "\tn"), Do::Nothing);
        assert!(matches!(press(&mut a, "x -i y\n"), Do::Background(_, v) if v == ["create", "--no-config", "x", "-i", "y"]));
        a.templates = vec![Info { name: "claude".into(), image: "img".into(), allow: vec!["@anthropic".into()], ..Default::default() }];
        press(&mut a, "n\tbox");
        t.draw(|f| a.draw(f)).unwrap();
        let screen: String = t.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("‹ claude ›") && screen.contains("network @anthropic"));
        assert!(matches!(press(&mut a, "\n"), Do::Background(_, v) if v == ["create", "--no-config", "--profile=claude", "box"]));
        // A deleted sandbox does not stay selected.
        a.receive(Msg::List(String::new(), Ok(vec![sb("one")])));
        assert_eq!(a.selected, "one");

        assert_eq!(press(&mut a, "m"), Do::Machines);
        a.receive(Msg::Machines(vec![json!({"name": "big", "state": "ready", "status": "running", "provider": "aws"})]));
        assert!(matches!(press(&mut a, "js"), Do::Background(_, v) if v == ["host", "stop", "big"]));
        assert_eq!(press(&mut a, "Dn"), Do::Nothing);
        assert!(matches!(press(&mut a, "nx root@h\n"), Do::Foreground(v) if v == ["host", "add", "x", "root@h"]));
        assert_eq!(press(&mut a, "\n"), Do::Use("big".into()));
        // What was on its way from the previous place is not shown here.
        a.receive(Msg::List(String::new(), Ok(vec![sb("one")])));
        assert!(a.sandboxes.is_empty() && a.selected.is_empty());
    }
}
