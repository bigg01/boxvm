// Render ```mermaid blocks, following the book's light or dark theme.
(() => {
  const dark = ['ayu', 'navy', 'coal'].some((t) => document.documentElement.classList.contains(t));
  for (const code of document.querySelectorAll('code.language-mermaid')) {
    const div = document.createElement('div');
    div.className = 'mermaid';
    div.textContent = code.textContent;
    code.closest('pre').replaceWith(div);
  }
  mermaid.initialize({ startOnLoad: true, theme: dark ? 'dark' : 'neutral' });
})();
