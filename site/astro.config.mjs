import starlight from '@astrojs/starlight';
import { defineConfig } from 'astro/config';
import { codigo } from './scripts/preparar.mjs';

const REPO = 'https://github.com/MiguelMacario/ds5-haptics-manager';
const SITE = 'https://miguelmacario.github.io';
const BASE = '/ds5-haptics-manager';

export default defineConfig({
  site: SITE,
  base: BASE,
  trailingSlash: 'always',
  outDir: '../target/site',
  // As imagens, os ícones e os sons são os do projeto, fora desta pasta.
  vite: { server: { fs: { allow: ['..'] } } },
  integrations: [
    starlight({
      title: 'DS5 Haptics Manager',
      logo: { src: '../docs/logo/kit/icone/icone.svg', alt: '' },
      favicon: '/icone.svg',
      locales: { root: { label: 'Português (Brasil)', lang: 'pt-BR' } },
      social: [{ icon: 'github', label: 'GitHub', href: REPO }],
      editLink: { baseUrl: `${REPO}/edit/main/site/` },
      customCss: ['./src/estilos/tema.css'],
      expressiveCode: { styleOverrides: { borderRadius: '12px' } },
      head: [{ tag: 'meta', attrs: { property: 'og:image', content: `${SITE}${BASE}/inicio.png` } }],
      components: {
        Footer: './src/componentes/Rodape.astro',
        PageTitle: './src/componentes/Titulo.astro',
        SocialIcons: './src/componentes/Atalhos.astro',
        ThemeProvider: './src/componentes/TemaInicial.astro',
        ThemeSelect: './src/componentes/EscolhaDeTema.astro',
      },
      sidebar: [
        {
          label: 'Guia',
          items: ['instalar', 'primeiro-uso', 'gatilhos', 'perfis', 'jogos', 'vibracao', 'modo', 'dongle', 'avisos', 'problemas', 'atualizar'].map((p) => `guia/${p}`),
        },
        { label: 'Código', collapsed: true, items: codigo.map((p) => `codigo/${p.pagina}`) },
        { label: 'Créditos', link: '/creditos/' },
      ],
    }),
  ],
});
