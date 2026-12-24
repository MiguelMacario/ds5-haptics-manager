const todos = (seletor, em = document) => [...em.querySelectorAll(seletor)];

// Abas: as setas andam entre elas, como o padrão pede
todos('[data-abas]').forEach((abas) => {
  const lista = abas.querySelector('.lista');
  const botoes = todos('[role=tab]', lista);
  const marcar = () => {
    const b = botoes.find((x) => x.getAttribute('aria-selected') === 'true');
    lista.style.setProperty('--x', `${b.offsetLeft}px`);
    lista.style.setProperty('--w', `${b.offsetWidth}px`);
  };
  const abrir = (b, foco) => {
    botoes.forEach((x) => {
      const esta = x === b;
      x.setAttribute('aria-selected', esta);
      x.tabIndex = esta ? 0 : -1;
      document.getElementById(x.getAttribute('aria-controls')).hidden = !esta;
    });
    marcar();
    if (foco) { b.focus(); b.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }
  };
  botoes.forEach((b, n) => {
    b.addEventListener('click', () => abrir(b));
    b.addEventListener('keydown', (e) => {
      const passo = { ArrowRight: n + 1, ArrowLeft: n - 1, Home: 0, End: botoes.length - 1 }[e.key];
      if (passo === undefined) return;
      e.preventDefault();
      abrir(botoes[(passo + botoes.length) % botoes.length], true);
    });
  });
  abas.classList.add('pronta');
  abrir(botoes[0]);
  requestAnimationFrame(() => abas.classList.add('solta')); // a marca só desliza depois de posta
  new ResizeObserver(marcar).observe(lista);
});
