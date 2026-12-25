// Um clique amplia as telas do app, o que ajuda no celular.
const lente = document.querySelector('.lente');
const maior = lente.querySelector('img');
for (const img of document.querySelectorAll('.sl-markdown-content img:not(.fixa)')) {
  const botao = document.createElement('button');
  botao.type = 'button';
  botao.className = 'ampliar';
  botao.setAttribute('aria-label', `Ampliar a imagem: ${img.alt}`);
  img.replaceWith(botao);
  botao.append(img);
  botao.addEventListener('click', () => {
    maior.src = img.currentSrc || img.src;
    maior.alt = img.alt;
    lente.showModal();
  });
}
lente.addEventListener('click', (e) => { if (e.target === lente) lente.close(); });
