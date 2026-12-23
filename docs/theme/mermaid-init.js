// Render ```mermaid blocks, in the colors of boxvm.css for the book's light or dark theme.
(() => {
  const dark = ['ayu', 'navy', 'coal'].some((t) => document.documentElement.classList.contains(t));
  for (const code of document.querySelectorAll('code.language-mermaid')) {
    const div = document.createElement('div');
    div.className = 'mermaid';
    div.textContent = code.textContent;
    code.closest('pre').replaceWith(div);
  }
  const css = getComputedStyle(document.documentElement);
  const color = (name) => css.getPropertyValue(name).trim();
  const [bg, panel, line, text, dim, accent] = ['--bg', '--panel', '--line', '--fg', '--dim', '--accent'].map(color);
  mermaid.initialize({
    startOnLoad: true,
    theme: 'base',
    themeVariables: {
      darkMode: dark, fontFamily: 'system-ui, sans-serif',
      background: panel, textColor: text, lineColor: dim, titleColor: dim,
      primaryColor: bg, primaryTextColor: text, primaryBorderColor: accent,
      secondaryColor: panel, tertiaryColor: panel, tertiaryBorderColor: line,
      clusterBkg: panel, clusterBorder: line, edgeLabelBackground: panel,
      actorLineColor: line, signalColor: dim, signalTextColor: text,
      labelBoxBkgColor: bg, labelBoxBorderColor: line, labelTextColor: text, loopTextColor: text,
      noteBkgColor: bg, noteBorderColor: line, noteTextColor: text,
    },
  });
})();
