# DS5 Haptics Manager

App de desktop para Linux que controla o DualSense (PS5) pelo cabo, pelo Bluetooth
ou pelo [DS5Dongle](https://github.com/loteran/DS5Dongle): gatilhos adaptativos,
luzes, vibração a partir do som, perfis por jogo e as configurações do dongle.
Escrito em Rust, com a interface em [iced](https://iced.rs).

**[Site e guia de uso](https://miguelmacario.github.io/ds5-haptics-manager/)**

![A página Início, com o controle conectado](docs/imagens/inicio.png)

> Projeto independente, feito por fãs. Não tem relação com a Sony nem é endossado
> por ela. DualSense, DualShock e PlayStation são marcas da Sony Interactive
> Entertainment, citadas só para dizer com que o app funciona.

## O que ele faz

- **Gatilhos:** presets para L2 e R2, e um modo em que eles reagem ao som do jogo.
- **Luzes:** cor e brilho da barra, e os LEDs de jogador.
- **Vibração pelo som:** o som do PC vira vibração, pelo cabo, pelo dongle ou pelo
  Bluetooth do PC.
- **Só o som do jogo no controle:** isole o jogo, e a música e a chamada de voz
  continuam no fone sem fazer o controle vibrar.
- **Perfis por jogo:** aplicados sozinhos quando o jogo da Steam abre, ou à mão.
- **Jogos:** mostra quais usam o DualSense, e o que fazer no Linux,
  com dados do PCGamingWiki, da Steam, do GE-Proton e do ProtonDB.
- **Controle virtual:** o DualSense aparece como Xbox 360 ou DualShock 4. A troca
  vale com a Steam aberta.
- **Ponte DSX:** recebe comandos de jogos e mods que falam com o DSX.
- **Dongle:** lê, altera, exporta e importa a configuração do DS5Dongle.

![A página Áudio, onde se isola o som de um app](docs/imagens/audio.png)

![Os gatilhos, na página Controle](docs/imagens/gatilhos.png)

## Preciso do dongle?

Não. O [DS5Dongle](https://github.com/loteran/DS5Dongle) só acrescenta recursos:

| | Cabo | Bluetooth do PC | DS5Dongle |
|---|---|---|---|
| Gatilhos, luzes, perfis, ponte DSX, controle virtual | sim | sim | sim |
| Gatilhos que reagem ao som | sim | sim | sim |
| Vibração a partir do som | sim, sem filtro | sim | sim |
| Auto Haptics: filtro e ganho, feitos no firmware | não | não | sim |

## Instalar

São necessários o Rust 1.85 ou mais novo, `pkg-config`, `libxkbcommon`, `wayland` e
`dbus`. No Arch e no CachyOS:

```bash
sudo pacman -S --needed git rust pkgconf libxkbcommon wayland dbus
```

No Ubuntu e no Debian, com o Rust instalado pelo [rustup](https://rustup.rs):

```bash
sudo apt install git pkg-config libxkbcommon-dev libwayland-dev libdbus-1-dev
```

Depois, em qualquer um:

```bash
git clone https://github.com/MiguelMacario/ds5-haptics-manager.git
```

```bash
cd ds5-haptics-manager && ./install.sh
```

Instala em `~/.local`, sem sudo. Desenvolvido e usado no CachyOS com KDE Plasma em
Wayland; em outros sistemas ainda foi pouco testado.

| Opção | Para quê | Sudo |
|---|---|---|
| `--autostart` | Abrir na bandeja ao entrar na sessão | não |
| `--audio` / `--no-audio` | Integração de áudio do DS5Dongle | não |
| `--uhid` / `--no-uhid` | Modo DualShock 4 | sim |
| `--hide` / `--no-hide` | Esconder o DualSense dos outros programas | sim |
| `--uninstall` | Remover o app, mantendo ajustes e perfis | não |

Para a vibração pelo som não é preciso usar o terminal. Em **Áudio**:

- **No cabo ou no dongle**, o app confere se o PipeWire está pronto e oferece
  **Configurar automaticamente**. Precisa do WirePlumber 0.5 ou mais novo.
- **No Bluetooth do PC**, basta ligar a chave. Ela começa desligada.

Depois de atualizar, saia do app pela bandeja e abra de novo: fechar a janela
só o esconde.

## Perfis por jogo

Crie o perfil em **Perfis** ou nos detalhes do jogo, em **Jogos**. Ele é aplicado
quando o jogo abre pela Steam e desfeito quando fecha.

Para aplicá-lo *antes* de o jogo abrir, use as opções de lançamento. Só é preciso
se o perfil troca o modo do controle e o jogo não percebe:

```
/home/SEU_USUARIO/.local/bin/ds5-profile "Nome do perfil" -- %command%
```

Use o caminho completo: a Steam aberta pelo menu não conhece o `PATH` do seu
terminal. O `install.sh` mostra a linha pronta no fim.

## Documentação

- [Documentação do código](docs/DOCUMENTACAO.md): arquitetura, módulos,
  protocolos, arquivos, testes e limitações.
- [Guia de uso](https://miguelmacario.github.io/ds5-haptics-manager/guia/primeiro-uso/).
- [Guia do logo](docs/logo/kit/GUIA.md).

## Créditos

Este projeto só existe porque outras pessoas publicaram o trabalho delas.

### Material que vem junto

| O quê | De quem | Licença | Onde |
|---|---|---|---|
| Integração de áudio com o PipeWire | [DS5Dongle](https://github.com/loteran/DS5Dongle), de loteran, a partir do [projeto de awalol](https://github.com/awalol/DS5Dongle) | MIT | `audio/` |
| Mudança opcional no firmware do dongle | [DS5Dongle](https://github.com/loteran/DS5Dongle), de loteran e awalol | MIT | `tools/dongle/` |
| Imagem do controle, no Início e no site | [Gamepad Asset Pack](https://github.com/AL2009man/Gamepad-Asset-Pack), de Al. Lopez (AL2009man) | MIT | `assets/gamepad-pack/` |
| Desenho das peças do controle, na página Teste e no site | [dualsense-tester](https://github.com/daidr/dualsense-tester), de Xuezhou Dai (daidr) | MIT | `assets/controller/` |
| Descrição do DualShock 4 virtual | [ds4linux](https://github.com/PalashDalsaniya/ds4linux), de Palash Dalsaniya | MIT | `assets/ds4/` |
| Ícones da interface | [Lucide](https://lucide.dev) e colaboradores | ISC | `assets/icons/ui/` |
| Fonte do site, Adwaita Sans | [Inter](https://github.com/rsms/inter) e projeto GNOME | OFL 1.1 | `site/src/fontes/` |

### Dados sobre os jogos

| O quê | De quem | Licença | Onde |
|---|---|---|---|
| O que cada jogo usa do DualSense | [PCGamingWiki](https://www.pcgamingwiki.com) e colaboradores | CC BY-NC-SA 3.0, sem uso comercial | `assets/pcgamingwiki/` |
| Relatos de jogos no Linux | [ProtonDB](https://www.protondb.com) e quem os escreveu | ODbL 1.0 | `assets/linux/` |
| Jogos com ajustes próprios | [GE-Proton](https://github.com/GloriousEggroll/proton-ge-custom), de GloriousEggroll | lidos do projeto | `assets/linux/` |

O app também consulta a loja da Steam e, com a sua chave, as capas do
[SteamGridDB](https://www.steamgriddb.com). As capas que aparecem nas imagens são
dos donos de cada jogo.

### Pesquisa em que o código se apoia

Nenhum arquivo destes projetos está aqui, mas o que eles descobriram ou
documentaram foi essencial:

- **Vibração pelo som no Bluetooth:** o formato dos pacotes foi descoberto por
  Sdore, no [SAxense](https://apps.sdore.me/SAxense)
  ([código](https://github.com/egormanga/SAxense)). O filtro que transforma som em
  vibração segue o do firmware do [DS5Dongle](https://github.com/loteran/DS5Dongle).
- **Comandos do controle:** o driver `hid-playstation` do Linux, a biblioteca
  [SDL](https://www.libsdl.org) e o [dualsensectl](https://github.com/nowrep/dualsensectl).
- **Ponte DSX:** segue os comandos do [DSX](https://dualsensex.com), de Paliverse.

### Feito com

[Rust](https://www.rust-lang.org) e [iced](https://iced.rs) no app;
[Astro](https://astro.build) e [Starlight](https://starlight.astro.build) no site.
O logo e os sons foram criados para este projeto.

Nenhum desses projetos tem relação com este nem o endossa. Falta alguém ou há algo
errado? [Avise](https://github.com/MiguelMacario/ds5-haptics-manager/issues), que
será corrigido.

## Licença

O código é [MIT](LICENSE). O que vem de outros projetos segue a licença de cada um,
que está na pasta indicada acima. Atenção aos dados do PCGamingWiki, que **não**
permitem uso comercial.
