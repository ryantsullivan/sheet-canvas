// The page works without this file: it adds copying, the whole picture on a click, and turning the pages of a
// draft that has them all in one file.
{
  for (const block of document.querySelectorAll('.code, .ask')) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = 'Copy';
    button.addEventListener('click', async () => {
      const text = block.querySelector('pre, p').textContent;
      try {
        await navigator.clipboard.writeText(text);
        button.textContent = 'Copied';
      } catch {
        button.textContent = 'Select it to copy';
      }
      setTimeout(() => (button.textContent = 'Copy'), 2000);
    });
    block.append(button);
  }

  const dialog = document.querySelector('dialog');
  const whole = dialog.querySelector('img');
  for (const shot of document.querySelectorAll('.shot')) {
    shot.addEventListener('click', (event) => {
      if (event.ctrlKey || event.metaKey || event.shiftKey) return;
      event.preventDefault();
      whole.src = shot.getAttribute('href');
      whole.alt = shot.firstElementChild.alt;
      dialog.showModal();
    });
  }
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog || event.target.tagName === 'BUTTON') dialog.close();
  });

  const pages = [...document.querySelectorAll('main[id]')];
  const show = () => {
    const at = document.getElementById(location.hash.slice(1)) ?? pages[0];
    const page = at.closest('main') ?? pages[0];
    for (const one of pages) one.hidden = one !== page;
    for (const link of document.querySelectorAll('header nav a')) {
      if (link.getAttribute('href') === `#${page.id}`) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    if (at === page) scrollTo(0, 0);
    else at.scrollIntoView();
  };
  if (pages.length > 1) {
    addEventListener('hashchange', show);
    show();
  }
}
