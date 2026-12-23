# The interactive shell of the cloud images: prompt, greeting and a seat belt.
# Everything the prompt shows comes from local files, so it never waits for the cloud.
[[ $- == *i* ]] || return 0
shopt -s checkwinsize histappend globstar
HISTSIZE=20000 HISTFILESIZE=20000 HISTCONTROL=ignoreboth HISTTIMEFORMAT='%F %T  '
[ -r /etc/bash_completion ] && . /etc/bash_completion
for _f in /usr/share/doc/fzf/examples/{key-bindings,completion}.bash; do [ -r $_f ] && . $_f; done
_state=$HOME/.config/boxvm-cloud
: "${CLOUD_PROD:=(^|[^a-z])(prod|prd|production|live)([^a-z]|$)}" # what counts as production

alias k=kubectl tf=tofu terraform=tofu ls='ls --color=auto' ll='ls -lh' grep='grep --color=auto'
complete -o default -F __start_kubectl k
case $BOXVM_CLOUD in
  aws) complete -C aws_completer aws; _tint=208 _logo=$'\e[1;38;5;208maws\e[0m' ;;
  azure) _tint=39 _logo=$'\e[1;38;5;39mazure\e[0m' ;;
  gcp) _tint=69 _logo=$'\e[1;38;5;69mg\e[38;5;203mc\e[38;5;221mp\e[0m'
    [ -r ~/google-cloud-sdk/completion.bash.inc ] && . ~/google-cloud-sdk/completion.bash.inc ;;
esac

# ---- Where am I? ----

_ini() { # FILE SECTION KEY
  awk -F ' *= *' -v s="[$2]" -v k="$3" '/^\[/ {in_ = ($0 == s)} in_ && $1 == k {print $2; exit}' "$1" 2>/dev/null
}
_left() { # until an ISO time, or "expired"
  local s=$(($(date -d "$1" +%s 2>/dev/null || echo 0) - EPOCHSECONDS))
  if ((s <= 0)); then echo expired; elif ((s < 5400)); then echo "$((s / 60))m"; else echo "$((s / 3600))h"; fi
}
_where() { # sets _who, _place and _time
  _who='' _place='' _time=''
  local p f c
  case $BOXVM_CLOUD in
    aws)
      p=${AWS_PROFILE:-default} f=${AWS_CONFIG_FILE:-$HOME/.aws/config}
      c="profile $p"; [ "$p" = default ] && c=default
      _place=${AWS_REGION:-${AWS_DEFAULT_REGION:-$(_ini "$f" "$c" region)}}
      if [ -n "$AWS_ACCESS_KEY_ID" ]; then _who='keys from env'
      elif [ -s "$f" ] || [ -s ~/.aws/credentials ]; then _who=$p; fi
      [ -n "$_who" ] && [ -r "$_state/account.$p" ] && _who+=" $(<"$_state/account.$p")"
      if [ -n "$(_ini "$f" "$c" sso_session)$(_ini "$f" "$c" sso_start_url)" ]; then
        f=$(jq -rs '[.[] | select(.accessToken) | .expiresAt] | max // empty' ~/.aws/sso/cache/*.json 2>/dev/null)
        [ -n "$f" ] && _time=$(_left "$f")
      fi ;;
    azure) # the file starts with a byte order mark
      _who=$(sed '1s/^\xef\xbb\xbf//' ~/.azure/azureProfile.json 2>/dev/null | jq -r 'first(.subscriptions[]? | select(.isDefault) | .name) // empty' 2>/dev/null)
      _place=$(_ini ~/.azure/config defaults location) ;;
    gcp)
      f=~/.config/gcloud; p=default; [ -r $f/active_config ] && p=$(<$f/active_config)
      _who=${CLOUDSDK_CORE_PROJECT:-$(_ini "$f/configurations/config_$p" core project)}
      [ -z "$_who" ] && _who=$(_ini "$f/configurations/config_$p" core account)
      _place=$(_ini "$f/configurations/config_$p" compute region) ;;
  esac
  _kube=$(awk '/^current-context:/ {print $2; exit}' "${KUBECONFIG:-$HOME/.kube/config}" 2>/dev/null)
  _kube=${_kube//\"/}; [[ $_kube == arn:*/* || $_kube == gke_* ]] && _kube=${_kube##*[/_]}
}
_is_prod() { local IFS=' ' x; x="$*"; [[ ${x,,} =~ $CLOUD_PROD ]]; }

# ---- The prompt ----

# Text from files and branch names is only ever put in through variables. Bash
# would run a $(command) in it if it were part of PS1 itself.
_c() { printf '\\[\e[%sm\\]' "$1"; }
_part() { # COLOR SYMBOL VARIABLE
  local v=${!3}; v=${v//[[:cntrl:]]/}; [ -n "$v" ] || return 0
  printf -v "$3" %s "${v:0:40}"
  PS1+="  $(_c "$1")$2\${$3}$(_c 0)"
}
_prompt() {
  local code=$? took=0
  [ -n "$_began" ] && took=$((EPOCHSECONDS - _began)); _began=''
  history -a
  _where
  _branch=$(git branch --show-current 2>/dev/null); [ -n "$_branch" ] && ! git diff --quiet HEAD 2>/dev/null && _branch+='*'
  _took=''; ((took >= 3)) && _took="$((took / 60))m$((took % 60))s"; ((took >= 3 && took < 60)) && _took="${took}s"
  local edge; edge=$(_c "38;5;$_tint")
  PS1="\n$edge╭─$(_c 0) ☁ \[${_logo//$'\e'/\\e}\]"
  # \[ \] hides everything between them from the line length, so the name stays on the first line.
  if _is_prod "$_who" "$_kube"; then PS1+=" $(_c '1;97;41') PROD $(_c 0)"; fi
  if [ -n "$_who" ]; then _part 1 '' _who; else _hint='not logged in: cloud login'; _part '2' '' _hint; fi
  _part 36 '◎ ' _place
  _part 34 '⎈ ' _kube
  _part 35 '⎇ ' _branch
  if [ "$_time" = expired ]; then _part 31 'login ' _time; else _part 2 'login ' _time; fi
  _part 2 'took ' _took
  PS1+="\n$edge╰─$(_c 0) \w "
  ((code)) && PS1+="$(_c 31)$code "
  PS1+="$(_c "1;$((code ? 31 : 32))")❯$(_c 0) "
  _title="${_who:-$BOXVM_CLOUD} ☁ ${PWD/#$HOME/\~}"
  printf '\e]0;%s\a' "${_title//[[:cntrl:]]/}"
}
PROMPT_COMMAND=_prompt PS2='   ┆ '
_zero=0
PS0='${_zero:0:$((_began = EPOCHSECONDS, 0))}' # remembers when a command starts, without a subshell

# ---- Seat belt ----

# In production, commands that take something away ask for its name first. This is
# for slips of the hand: scripts and `command aws ...` are not asked. What an
# account may do is decided by its role.
_belt() {
  local a at what=
  for a in "${@:2}"; do
    case $a in
      --help | help | --dry-run* | --dryrun) what=''; break ;;
      delete* | destroy | -destroy | --delete | terminate* | remove* | purge* | rm | rb | uninstall | drain | deallocate | stop* | deregister* | revoke* | reset*) what=$a ;;
    esac
  done
  if [ -n "$what" ] && [ -t 0 ] && [ -t 1 ]; then
    _where
    at=$_who; case $1 in kubectl | helm) at=$_kube ;; esac
    if _is_prod "$at"; then
      at=${at//[[:cntrl:]]/}
      printf '\e[1;97;41m PROD \e[0m \e[1m%s\e[0m in \e[1m%s\e[0m\n' "$1 … $what" "$at" >&2
      read -rp 'Type that name to go on: ' a
      [ "$a" = "$at" ] || { echo 'Nothing was done.' >&2; return 1; }
    fi
  fi
  command "$@"
}
for _f in aws az gcloud gsutil kubectl helm tofu eksctl; do type -P $_f >/dev/null && eval "$_f() { _belt $_f \"\$@\"; }"; done
unset _f

# `cloud use` and `cloud region` choose for this shell and for new ones.
_choice() { [ -r "$_state/profile" ] && export AWS_PROFILE="$(<"$_state/profile")"; return 0; }
cloud() { command cloud "$@"; local r=$?; [[ $1 == use || $1 == login ]] && _choice; return $r; }
complete -W 'login whoami use region k8s ls cost tools tip help' cloud
[ "$BOXVM_CLOUD" = aws ] && [ -z "$AWS_PROFILE" ] && _choice

[ -z "$TMUX" ] && [ -z "$_greeted" ] && command cloud hello
export _greeted=1
