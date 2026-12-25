# Documentação do código

DS5 Haptics Manager, versão 0.1.0. Escrita a partir do código em 16/12/2026.

Para instalar e usar, comece pelo [README](../README.md). Este documento é para
quem vai ler ou mudar o código.

## Índice

1. [Visão geral](#1-visão-geral)
2. [Estrutura de pastas](#2-estrutura-de-pastas)
3. [Conceitos](#3-conceitos)
4. [Crate `ds5`: falar com o controle](#4-crate-ds5-falar-com-o-controle)
5. [Crate `ds5-service`: as regras do app](#5-crate-ds5-service-as-regras-do-app)
6. [Análise de áudio (`dsp`)](#6-análise-de-áudio-dsp)
7. [Crate `ds5-app`: a janela](#7-crate-ds5-app-a-janela)
8. [Programas de linha de comando](#8-programas-de-linha-de-comando)
9. [Esconder o DualSense](#9-esconder-o-dualsense)
10. [Áudio e PipeWire](#10-áudio-e-pipewire)
11. [Protocolos](#11-protocolos)
12. [Arquivos, configurações e variáveis](#12-arquivos-configurações-e-variáveis)
13. [Threads e locks](#13-threads-e-locks)
14. [Instalador](#14-instalador)
15. [Compilar, testar e depurar](#15-compilar-testar-e-depurar)
16. [Limitações conhecidas](#16-limitações-conhecidas)
17. [Créditos e licenças](#17-créditos-e-licenças)

---

## 1. Visão geral

O projeto é um workspace Cargo em três camadas. Cada uma só conhece a de baixo.

```
┌───────────────────────────────────────────────────────────┐
│ ds5-app        janela, bandeja, tema, desfoque            │
├───────────────────────────────────────────────────────────┤
│ ds5-service    ajustes, perfis, ponte DSX, áudio,         │
│                controle virtual, notificações             │
├───────────────────────────────────────────────────────────┤
│ ds5            hidraw: ler, escrever, gatilhos, dongle    │
└───────────────────────────────────────────────────────────┘
        │                  │                    │
   /dev/hidraw*      PipeWire, D-Bus      /dev/uinput, /dev/uhid
```

Não há processo em segundo plano separado. A janela chama o serviço
diretamente, na mesma memória. Fechar a janela mantém o serviço vivo na
bandeja; **Sair** encerra os dois.

| Pacote | Binário | Papel |
|---|---|---|
| `crates/ds5` | — | Biblioteca: DualSense e DS5Dongle por hidraw |
| `crates/ds5-service` | — | Biblioteca: tudo o que não é HID puro nem tela |
| `crates/ds5-app` | `ds5-haptics-manager` | O app |
| `tools/ds5ctl` | `ds5ctl` | Controle pelo terminal, para testes |
| `tools/ds5-profile` | `ds5-profile` | Aplica um perfil em volta de um jogo |
| `tools/ds5-hide` | `ds5-hide-helper`, `ds5-open` | Parte privilegiada do esconderijo |

### O caminho de um comando

Exemplo: clicar em uma cor pronta em **Controle → Luzes**.

1. O botão gera `Message::PickColor`, tratada em `App::update`.
2. `Service::set_lightbar` grava a escolha e monta um `Output`.
3. `DualSense::send` escolhe o formato pelo barramento: relatório `0x02` no USB
   e no dongle, `0x31` com CRC no Bluetooth.
4. `HidRaw::write_report` escreve em `/dev/hidrawN`.
5. O resultado volta como aviso na parte de baixo da janela.

## 2. Estrutura de pastas

| Caminho | Conteúdo |
|---|---|
| `crates/`, `tools/` | Código Rust (tabela acima) |
| `tools/sound/` | Como os sons do app foram feitos |
| `tools/*.py` | Geradores: logo, imagem do controle e vetores de teste |
| `assets/` | Ícones, desenhos do controle, som de conexão, descriptor do DS4 |
| `audio/` | Integração de áudio do DS5Dongle (WirePlumber e systemd) |
| `udev/` | Regras do modo PS4 e do esconderijo |
| `polkit/` | Permissão para esconder sem digitar senha |
| `docs/` | Esta documentação, imagens e o logo |
| `site/` | O site, em [Starlight](https://starlight.astro.build): `npm ci` e `npm run build` nessa pasta o montam em `site/dist`, e a [Vercel](https://vercel.com) o publica a cada envio, a partir dessa pasta, como diz `site/vercel.json`. As páginas do código saem deste documento. |
| `install.sh` | Instala e remove tudo |

## 3. Conceitos

**Nó hidraw.** Arquivo `/dev/hidrawN` que representa o controle. Todo o acesso é
feito por ele com `read`, `write` e `ioctl`. O projeto não usa libusb: abrir o
controle por ela solta o driver `hid_playstation` do kernel, e os jogos perdem o
controle.

**DS5Dongle.** Um Raspberry Pi Pico 2 W que conversa com o controle por
Bluetooth e se apresenta ao PC como um DualSense no USB. Tem o mesmo VID:PID do
controle de verdade, por isso é reconhecido por um relatório que só ele responde.

**Presença.** O nó existir não quer dizer que o controle está ligado: com o
dongle, o nó fica lá o tempo todo, e o firmware v0.7.2 continua repetindo o
último relatório. Por isso o app só considera o controle presente quando **dois
relatórios seguidos são diferentes**.

| `NodeState` | Significado |
|---|---|
| `Flowing` | Relatórios mudando: controle ligado |
| `Silent` | Nó aberto, sem novidade: dongle sem controle |
| `Blocked` | O nó existe, mas a permissão foi negada |
| `Absent` | Não deu para abrir ou ler |

**Par de canais (`Role`).** A saída de áudio do controle tem quatro canais.
AUX0/1 (`speaker`) são o alto-falante e o fone; AUX2/3 (`haptics`) são os
atuadores.

**Preset.** Efeito de gatilho com nome, como "Firme" ou "Arco". É o estado de
repouso: quando um jogo ou o áudio soltam o gatilho, ele volta ao preset.

**Efeito adaptativo.** Cada gatilho recebe um modo e dez bytes de parâmetros. O
curso é dividido em dez posições (0 a 9).

## 4. Crate `ds5`: falar com o controle

Não conhece configuração, perfil nem interface.

| Módulo | Responsabilidade | Principais itens |
|---|---|---|
| `discovery` | Achar os nós por VID:PID no sysfs; bateria do kernel | `Node`, `Bus`, `nodes()`, `battery_of()` |
| `hidraw` | Abrir, ler, escrever, feature reports, sondar presença | `HidRaw`, `NodeState`, `probe()` |
| `link` | Dizer se a ligação é cabo, dongle ou Bluetooth | `Link`, `identify()`, `guess()` |
| `haptics` | Vibração pelo som no Bluetooth: pacotes do relatório `0x32` | `Stream` |
| `device` | Escritor que reencontra o nó; leitor em thread própria | `DualSense`, `InputReader` |
| `input` | Decodificar relatórios de entrada | `InputState`, `Button`, `parse()` |
| `output` | Montar o bloco de estado e os relatórios de saída | `Output`, `PlayerLeds`, `scale_color()` |
| `trigger` | Efeitos de gatilho, limites e codificação | `TriggerEffect`, `Side` |
| `presets` | Os presets com nome | `PRESETS`, `resolve()` |
| `dongle` | Configuração do DS5Dongle | `Dongle`, `Layout`, `Config` |
| `virtual_pad` | Controles virtuais Xbox 360 e DualShock 4 | `Xbox360Pad`, `DualShock4` |
| `hide` | Quais nós esconder, e como abri-los mesmo assim | `pad_nodes()`, `open_hidden()` |

### Pontos que merecem atenção

- **`HidRaw::open` é o único lugar que abre nós.** Se a permissão for negada e o
  nó estiver escondido por este app, ele recorre ao `ds5-open`. Assim leitura,
  gatilhos, dongle e `ds5ctl` funcionam com o controle escondido.
- **`Output` só muda o que você preencher.** Cada campo é opcional, e o controle
  ignora as seções sem a marca correspondente. A vibração é a exceção: um
  relatório que não fala dela a desliga. Por isso `DualSense::send` repete os
  motores ligados em todos os relatórios, até receber `(0, 0)`.
- **`DualSense::send`** manda, na primeira escrita de cada conexão, um relatório
  à parte que tira os LEDs do controle do firmware sem fio.
- **`generation()`** aumenta a cada nó aberto. Quem guarda efeitos em cache usa
  esse número para saber que precisa reenviar.
- **`follow(path)`** faz o escritor acompanhar o controle quando ele muda do
  dongle para o cabo com o dongle ainda conectado.
- **`TriggerEffect::from_args`** limita todo parâmetro ao que o firmware aceita.
  Qualquer valor vindo de jogo ou usuário resulta em um efeito válido.

### Como a ligação é identificada

`link::identify` responde `Bluetooth` pelo barramento. No USB, pede o relatório
`0xF7`:

| Resposta | Conclusão |
|---|---|
| Configuração válida | Dongle |
| Erro `EPIPE` | Cabo: o controle recusa um relatório que não conhece |
| Outro erro | Desconhecido; pergunta de novo depois |

Enquanto não há resposta, `guess` decide pelo endereço: o dongle não tem um
próprio (`HID_UNIQ` vazio ou só zeros).

### Presets

| Id | Nome | Modo | Parâmetros |
|---|---|---|---|
| `off` | Normal | off | — |
| `soft` | Suave | feedback | 3, 2 |
| `medium` | Médio | feedback | 3, 4 |
| `hard` | Firme | feedback | 4, 6 |
| `very-hard` | Muito firme | feedback | 5, 8 |
| `feedback` | Feedback (cheio) | feedback | 0, 8 |
| `weapon` | Arma | weapon | 2, 6, 8 |
| `weapon-light` | Arma leve | weapon | 2, 5, 4 |
| `bow` | Arco | bow | 1, 4, 8, 8 |
| `machine-gun` | Metralhadora | machine | 1, 9, 7, 7, 40, 0 |
| `galloping` | Galope | galloping | 0, 9, 1, 5, 5 |
| `vibration` | Vibração | vibration | 0, 6, 60 |

Um id desconhecido vale como `off`.

## 5. Crate `ds5-service`: as regras do app

`Service` (em `service.rs`) é a única porta de entrada. `Service::start(assets)`
devolve um `Arc<Service>` já funcionando. Os assuntos dele ficam em `service/`:

| Arquivo | Assunto |
|---|---|
| `service.rs` | As estruturas, o início, o laço de monitoramento, luz, gatilhos e o fim |
| `state.rs` | `Inner`: o que o app sabe e o que envia ao controle |
| `links.rs` | Em que nó o controle está e por qual ligação |
| `profiles.rs` | Aplicar, salvar e desfazer perfis; acompanhar os jogos |
| `virtual_pad.rs` | Controle virtual e esconderijo |
| `analysis.rs` | Gatilhos por áudio e ganho automático |
| `routing.rs` | Saídas, pares de canais e apps isolados |
| `udp.rs` | Ponte DSX |
| `dongle_config.rs` | Ajustes do dongle e o que um perfil mudou neles |

Os outros módulos do crate não conhecem o `Service`:

| Módulo | Responsabilidade |
|---|---|
| `service` | Junta tudo; laço de monitoramento; API usada pela janela |
| `settings` | Ajustes do usuário, validados campo a campo |
| `profiles` | O que é um perfil, e o arquivo deles |
| `auto_profile` | Decide quando o perfil de um jogo entra e sai; puro |
| `dongle_copies` | Cópias dos ajustes do dongle, e perceber que eles se perderam |
| `games` | Quais jogos usam o DualSense: dados do PCGamingWiki e loja da Steam |
| `bridge` | Ponte UDP: recebe, guarda o estado desejado e aplica |
| `dsx` | Decodifica os pacotes; puro, sem rede nem controle |
| `pipewire` | Saídas, pares de canais, isolar um app, tom de teste |
| `bt_haptics` | O som do PC, filtrado, para um controle no Bluetooth |
| `audio_setup` | Confere e faz a configuração do PipeWire |
| `virtual_mode` | Mantém o controle virtual vivo |
| `hide` | Decide quando esconder e chama o ajudante |
| `gate` | Explica por que um nó não abre |
| `steam` | Jogos instalados, capas e jogo em execução |
| `notify` | Notificações, os sons delas e os avisos de bateria |
| `events` | Histórico das últimas 500 mensagens |
| `linux` | O que cada jogo pede no Linux: Proton, ajustes e relatos |
| `covers` | Capas do SteamGridDB: chave, pedidos e cópias reduzidas |
| `paths` | Onde ficam os arquivos |
| `dsp` | Análise de áudio ([seção 6](#6-análise-de-áudio-dsp)) |

### O que acontece ao iniciar

1. Lê ajustes e perfis.
2. Se um esconderijo sobrou de uma sessão encerrada à força, mostra o DualSense.
3. Sonda o controle e reaplica luz, LEDs e gatilhos, sem notificar.
4. Inicia o laço de monitoramento, a ponte DSX e o modo virtual salvo.
5. Devolve o ganho emprestado do dongle, se a última sessão não devolveu.
6. Liga a análise de áudio, se algum recurso precisar dela.

### O laço de monitoramento

A cada **1,5 s**, a thread `ds5-monitor`:

- sonda todos os nós e escolhe o que está em uso (`look`);
- trata conexão, desconexão e troca de nó;
- atualiza bateria e motivo de bloqueio;
- refaz ligações de áudio de um app isolado, se o jogo as recriou;
- confere se o esconderijo está de acordo com a escolha do usuário.

A cada três voltas, procura o dongle se a análise estiver ouvindo a saída
padrão do PC.

### API por assunto

| Assunto | Funções |
|---|---|
| Estado | `snapshot`, `input`, `acquire_input`, `release_input`, `update_settings` |
| Eventos | `event`, `events_since`, `clear_events` |
| Luz e gatilhos | `set_lightbar`, `set_player_leds`, `set_trigger`, `test_trigger`, `release` |
| Perfis | `catalog`, `profile_names`, `profile`, `profile_now`, `apply_profile`, `store_profile`, `dongle_for_profile`, `delete_profile`, `restore_defaults` |
| Controle virtual | `virtual_unavailable`, `set_virtual_mode`, `set_hide` |
| Áudio | `audio_setup`, `repair_audio_setup`, `audio_info`, `set_sink`, `set_role`, `isolate_app`, `isolated_app`, `restore_audio`, `align_dongle_with_role`, `test_tone`, `change_audio`, `audio_status` |
| Ponte DSX | `start_udp`, `stop_udp`, `udp_running`, `set_udp`, `set_udp_port`, `udp_stats`, `udp_driving` |
| Dongle | `dongle_read`, `dongle_save`, `dongle_export`, `dongle_files`, `dongle_import`, `restore_dongle`, `accept_dongle` |
| Fim | `shutdown` |

`snapshot()` é barata e devolve tudo o que a tela mostra. As funções de dongle,
PipeWire, controle virtual e esconderijo podem demorar: a janela as chama fora
da thread da interface.

### Quem manda no gatilho

Quando mais de uma fonte quer o mesmo gatilho, a ordem é:

1. **Jogo por DSX**, enquanto a ponte guardar um comando para aquele gatilho.
2. **Gatilhos por áudio**.
3. **Preset** do perfil ativo ou do usuário.

Um jogo com gatilhos próprios (`with_own_triggers`, dos dados do PCGamingWiki)
fica acima dos itens 2 e 3 enquanto está aberto: o app os solta uma vez e não
escreve mais neles. Isso não vale se o perfil ativo pedir algo dos gatilhos, ou se
o usuário mexer neles com o jogo aberto. Faz parte de "Acompanhar os jogos".

O botão **Testar** segura o gatilho por 3 segundos. Nesse tempo o áudio espera,
mas um comando novo de um jogo por DSX ainda passa por cima.

A ponte guarda o comando até receber `restore` ou o reset do DSX, ou ser desligada. Não há tempo
limite, de propósito: um jogo pode definir o gatilho uma vez só.

### Perfis

Um perfil ativo muda o que está no controle sem alterar os ajustes do usuário.
`restore_defaults` volta para a luz e os presets dele.

Luz, LEDs e gatilhos por áudio do perfil ficam em `Overlay`, por cima dos ajustes,
e `effective` junta os dois. Cada um vale até você mudar aquilo à mão, e volta
quando o controle reconecta. O modo do controle também muda sem ser salvo. Excluir
o perfil ativo o desfaz.

**Automático** (`auto_profiles`). A cada 3 s a thread `ds5-games` procura um jogo
aberto pela Steam. O perfil com o nome dele é aplicado, e desfeito duas buscas
depois de ele fechar. Um perfil escolhido à mão ou pelo `ds5-profile` é respeitado,
e um desfeito à mão não volta até o jogo abrir de novo. Um perfil criado com o jogo
já aberto entra na hora.

O jogo já está abrindo quando o perfil entra. Se o perfil troca o **modo do
controle**, alguns jogos podem não notar: nesse caso, use o `ds5-profile` nas
opções de lançamento.

Ajustes de dongle de um perfil vão só para a **RAM** do dongle, nunca para a
flash. O app guarda o que o perfil mudou e devolve ao desfazê-lo, ao trocar de
perfil e ao sair. A página Dongle e os backups mostram os seus valores, não os
do perfil. Gravar por ela encerra os ajustes de dongle do perfil.

### Jogos e suporte ao DualSense

O módulo `games` não passa por `Service`: a janela o chama direto. Ele junta
duas fontes que se completam.

- **PCGamingWiki:** diz se cada recurso é nativo, limitado ou precisa de ajuste
  manual. Os dados vêm com o app, em `assets/pcgamingwiki/games.json`. O wiki só
  responde a navegadores (HTTP 403 para o resto), então o app não o consulta.
- **Loja da Steam:** diz se o jogo aceita o DualSense por USB e por Bluetooth,
  mas nada sobre gatilhos. É consultada com o `curl`: ao abrir a página, com os
  AppIDs instalados; ao escolher um jogo; e quando o usuário pede uma busca.

Os dados do wiki têm licença própria, **CC BY-NC-SA 3.0**, e não MIT. Por isso
ficam em um arquivo separado, fora do executável, com o crédito em
`assets/pcgamingwiki/LICENSE.md` e na tela.

**Atualizar os dados.** É um passo de quem mantém o projeto:

1. Rode `python3 -I tools/pcgw/build.py --query` e abra o endereço no navegador.
2. Copie o texto da tela para um arquivo, como `lista.json`. Salvar pelo
   navegador pode gravar a verificação do site no lugar dos dados.
3. Salve em HTML as listas de
   [touchpad](https://www.pcgamingwiki.com/wiki/List_of_games_that_support_touchpad) e de
   [microfone](https://www.pcgamingwiki.com/wiki/List_of_games_that_support_microphone_control),
   que não existem na consulta.
4. Rode `python3 -I tools/pcgw/build.py lista.json touchpad.html microfone.html`.

O script para se a consulta bater no limite de 5000 jogos ou se faltar uma
coluna. Da lista de touchpad, só vale a parte do DualShock 4.

Um recurso ausente em `Game::support` é desconhecido ("Sem registro"), e não
negado ("Não tem"). A lista desenha 80 jogos por vez (`MORE_GAMES`); a busca e os
filtros alcançam todos.

`find` procura pelo nome e depois pelo AppID. Se só a edição ou o ano forem diferentes, ele devolve
o jogo e avisa que o nome não é o mesmo; a tela mostra esse aviso.

### Avisos de bateria

`BatteryAlert` avisa uma vez de cada coisa: bateria baixa (`LOW`, 30%), quase no
fim (`CRITICAL`, 15%) e carregada. Carregar rearma os avisos, e passar de 40%
também.

- O controle informa a bateria em degraus de dez (5, 15, 25, 35…). Por isso, o
  aviso dos 30% sai quando ele chega a **25%**.
- "Carregada" só vale para quem viu o controle carregando: conectar um já cheio
  não avisa.
- Fora da faixa de temperatura, o kernel informa 0% e "Not charging". Essa leitura
  é ignorada.

### Encerramento

`shutdown` segue esta ordem, e ela importa:

1. mostra o DualSense, antes de o controle virtual sumir;
2. para o controle virtual;
3. para a análise de áudio e devolve o ganho e os ajustes de perfil do dongle;
4. para a ponte DSX;
5. desfaz o isolamento de áudio;
6. para os motores e volta para a sua luz e os seus presets, mesmo com um perfil ativo.

## 6. Análise de áudio (`dsp`)

Lê o som que vai para o controle e age sobre ele. Trabalha em blocos de **512
amostras a 48 kHz** (10,7 ms).

```
pw-cat ──> capture ──> Analyzer ──> Reading ──┬──> triggers ──> gatilhos
         (ds5-capture)   (ds5-dsp)            └──> haptics  ──> ganho do dongle
```

| Módulo | O que faz |
|---|---|
| `capture` | Grava com `pw-cat`; fila de até 85 ms, descarta o mais velho |
| `envelope` | Energia do bloco e normalização pelo volume do próprio jogo |
| `transient` | Detecta o início de sons fortes |
| `bands` | Energia em nove faixas e inclinação grave/agudo, sem FFT |
| `triggers` | Transforma a leitura em efeito de gatilho |
| `haptics` | Ajusta uma vez por jogo o ganho de vibração do dongle |
| `engine` | Dona das threads; liga as partes |

### O que sai de cada bloco (`Reading`)

- **`level`**: o quanto o som se destaca do fundo recente. Um som constante some.
- **`absolute`**: o quanto está alto para este jogo.
- **`transient`**: força do evento no bloco em que ele acontece; zero nos demais.
- **`tilt`**: de -1 (grave) a +1 (agudo).
- **`calibrated`**: se já ouviu o bastante para confiar na normalização.

Um evento exige duas coisas: som acima da linha de base **e** uma subida em
relação ao bloco anterior. É isso que separa uma explosão longa de uma rajada.

### Gatilhos por áudio

| Modo | Comportamento |
|---|---|
| `impact` | Firma a cada som forte, por 100 ms, ou mais se o som continuar |
| `continuous` | A força acompanha o nível do som, suavizada em 250 ms |

Com a análise de frequência ligada, graves seguram 180 ms e agudos 70 ms. Há no
máximo uma escrita a cada **40 ms** por gatilho, porque ela divide o rádio com a
vibração.

### Ganho automático

Deixa um jogo baixo vibrar como um alto. Aprende por **45 s**, decide uma vez e
só volta a decidir após 20 s de silêncio, que indicam outro jogo.

O ganho é do usuário, então a mudança é tratada como **empréstimo**: o valor
original é gravado antes da primeira escrita, a mudança fica só na RAM do
dongle, e o original é devolvido e conferido ao desligar. Se o app for morto, a
devolução acontece na próxima abertura. O valor emprestado nunca aparece na
tela, em backups ou em perfis.

Só funciona com os canais em `speaker` (AUX0/1): o firmware não aplica esse
ganho ao par AUX2/3.

### Cuidados na captura

- Sem `stream.capture.sink`, o PipeWire entrega o **microfone**.
- Sem o mapa de canais da saída, os quatro canais AUX chegam zerados.
- O `object.serial` muda quando o dongle reconecta; por isso o alvo é procurado
  de novo antes de cada reinício.

## 7. Crate `ds5-app`: a janela

| Arquivo | Conteúdo |
|---|---|
| `main.rs` | Ponto de entrada, pasta de assets, instância única |
| `app.rs` | O que todas as páginas usam: estado, mensagens, barra lateral, avisos |
| `app/*.rs` | Uma página por arquivo, mais `widgets.rs` (componentes comuns) e `capas.rs` |
| `style.rs` | Cores, estilos dos componentes e ícones |
| `blur.rs` | Pede ao ambiente o desfoque atrás da janela |
| `system.rs` | Tema do sistema, D-Bus, bandeja e sinais |
| `controller_view.rs` | Desenho do controle ao vivo, na página Teste |
| `meters.rs` | Movimento das barras de áudio entre duas leituras |
| `splash.rs` | A animação ao abrir |
| `motion.rs` | As animações de mudança: conexão, página, avisos, perfil e bateria |
| `slide.rs` | Widgets que deslizam: chave, marca de escolha e controles que se abrem |
| `dongle_form.rs` | Campos, faixas e explicações da página Dongle |

### Modelo

Segue a arquitetura do iced: `App` guarda o estado, `view` desenha, e cada ação
vira uma `Message` tratada em `update`.

Cada página é um `impl App` no arquivo dela. Jogos, Capas, Perfis e Dongle têm
muito o que lembrar, por isso têm também:

- um `State` próprio, em `self.games`, `self.covers`, `self.profiles` e `self.dongle`;
- mensagens próprias, como `Message::Games(GamesMessage::Search(…))`;
- um `update_games`, `update_covers` etc., no mesmo arquivo.

Para uma página nova: crie o arquivo em `app/`, inclua a página em `Page` e
chame a função dela em `view`. O que for lógica pura vai para o `State`, que pode
ser testado sem abrir a janela.

| Evento | Intervalo | Quando |
|---|---|---|
| `Tick` | 250 ms | Sempre: estado, eventos, bandeja e sinais |
| `InputTick` | 33 ms | Páginas Início e Teste |
| `MeterTick` | 66 ms | Áudio, Controle e Diagnóstico, com a análise ligada |
| `MeterFrame` | 16 ms | Só com uma barra de áudio na tela e em movimento |

Chamadas demoradas passam por `blocking(...)`, que as roda em outra thread e
devolve o resultado como mensagem. `begin("Trocando…")` marca o app como
ocupado, e o texto aparece se passar de 250 ms. Confirmações somem sozinhas;
erros ficam até serem fechados.

### Páginas

| Grupo | Páginas |
|---|---|
| Uso | Início, Controle, Perfis, Jogos, Áudio, Dongle |
| Ferramentas | Teste, Diagnóstico, Eventos |
| Rodapé | Configurações |

A barra lateral separa os grupos com uma linha, sem títulos. No topo, o cartão
do controle mostra a conexão e a bateria em qualquer página e leva ao Início.

**Para criar uma página:** acrescente uma variante em `Page`; preencha `title`,
`description` e `icon`; ponha-a em `NAV`; e chame a função dela em `view`.

Em **Jogos**, cada jogo da lista é um cartão. Os ícones dos recursos são os
mesmos dos filtros e dos detalhes (`feature_icon`), e em amarelo quando o
suporte é limitado ou pede ajuste manual.

**Perfis** tem o mesmo desenho, com as mesmas peças de `widgets.rs`: `game_card`
na lista e `game_head` no topo dos detalhes. Mude nelas, e as duas páginas mudam.
Os blocos (`open_tile`) abrem os controles daquela parte do perfil, que são os
mesmos da página Controle: `light_controls`, `preset_choice` e `audio_controls`.
O que um perfil ajusta está em `parts`, de onde saem os ícones da lista e os blocos.

- **`draft`** é o que está na tela, e cada mudança é um `Edit`. Se o jogo já tem
  perfil, ela é gravada na hora (`store_profile`), uma de cada vez e sempre a mais
  nova. Se o perfil estiver valendo, muda também no controle.
- **Sem perfil**, o rascunho começa com os ajustes de agora (`profile_now`) e só vai
  para o disco em **Criar perfil**. Trocar de jogo não o perde (`started`).

#### Jogos no Linux

A parte **No Linux** diz qual Proton usar e o que ajustar. Ela aparece nos jogos
com gatilhos ou haptics e nos que têm registro em `assets/linux/games.json`. Um
jogo com versão para Linux não a mostra. Não existe uma lista pronta disso, então
o arquivo junta duas fontes, por AppID:

| Campo | De onde vem |
|---|---|
| `ge` | Ajustes que o GE-Proton faz sozinho no jogo, lidos do código dele |
| `since` | Primeira versão boa do GE-Proton para o jogo, das notas de lançamento |
| `report` | Resumo em português de um relato do ProtonDB, com mês e Proton |

`ge_proton` é a versão lida, e é também a que a tela recomenda.

A primeira linha diz qual Proton rodou o jogo por último **neste PC**, e `fit` diz
se ele serve. `last_proton` o descobre pelo `config_info` do prefixo do jogo. Não
usa o arquivo `version` do prefixo, que é igual em Protons diferentes. Trocar o
Proton na Steam só aparece depois de abrir o jogo com o novo.

**Atualizar os ajustes:** baixe o arquivo `proton` da versão nova no GitHub e rode
`python3 -I tools/linux/build.py proton 11-19`, com o número dela. O script só lê
o arquivo e mantém `since` e `report`.

**Atualizar os relatos:** é um trabalho manual, a partir dos
[dados exportados](https://github.com/bdefore/protondb-data).

- Leia o relato inteiro. Um deles dizia que os recursos não funcionavam porque a
  própria pessoa tinha desligado o acesso ao controle.
- Quando o Proton não é da lista do site, a versão está em `notes.variant`.
- Deixe de fora relatos ambíguos e truques que os Protons novos dispensam, como
  editar a configuração do ALSA.

O arquivo segue a **ODbL 1.0**, como os dados do ProtonDB, e não a MIT.

#### Capas

Sem chave, o app mostra as capas que a Steam guarda dos jogos instalados. Com
uma chave do SteamGridDB, salva em **Configurações**, as capas vêm de lá,
também na lista **Todos**.

- A chave é gratuita e pessoal: cada pessoa cria a sua em
  <https://www.steamgriddb.com/profile/preferences>. **Nunca a ponha no
  repositório.** Ela vai ao `curl` pela entrada padrão, e não pelos argumentos,
  que outros programas podem ler.
- O app pede só as capas da tela, até 40 jogos por chamada, e espera a lista
  parar por 400 ms. O SteamGridDB recebe o código Steam desses jogos.
- A resposta para vários jogos vem na ordem do pedido, sem dizer de quem é cada
  capa. Por isso, uma resposta com outra quantidade é recusada.
- Cada capa é reduzida para 160×240. Um jogo sem capa só é consultado de novo
  depois de 30 dias.
- Jogos sem código da Steam mostram as iniciais.
- Os termos do site permitem uso pessoal e não comercial. Não distribua as
  capas com o projeto.

### Aparência

`Tokens` reúne todas as cores, em versão escura e clara. Nenhuma tela usa cor
solta.

- A paleta vem do logo: violeta `#5A2FE0` e lilás `#B9A3FF`. O app segue o modo
  claro ou escuro do sistema, mas **não** a cor de destaque dele.
- `accent` é para texto e ícones; `fill` é para controles preenchidos.
- Dois testes em `style.rs` exigem contraste de 4,5:1 nos textos. Um deles
  verifica o modo translúcido sobre branco e sobre preto.

**Duas armadilhas de cor.** A placa de vídeo mistura transparências em luz
linear, e o resultado sai mais claro que o calculado. Por isso selos e avisos
usam cores opacas já misturadas (`soft`), e o fundo translúcido passa por
`for_compositor`.

### Movimento

**A abertura** (`splash.rs`) aparece só na primeira janela, e não a cada volta da
bandeja. O logo surge, as barras dele tremem e soltam ondas, e tudo se dissolve na
página em 1,9 s.

- Não espera por nada: a página carrega por baixo enquanto isso.
- O relógio começa no primeiro quadro, e um quadro lento conta no máximo 40 ms: sem
  isso, o início se perdia enquanto as fontes carregam.
- Um clique vai direto ao fim. Com "reduzir movimento", ou com `opening` desligado,
  ela não existe.
- O logo é desenhado por código, para mover cada parte. Se o SVG mudar, mude
  `letter` e `bar` também.

**As mudanças** (`motion.rs`) usam os mesmos gestos da abertura:

| Quando | O que se move |
|---|---|
| O controle conecta, com o Início aberto | O desenho acende, treme e solta ondas; ao desconectar, se apaga |
| A página troca | A nova sobe 12 pontos, saindo do fundo, em 0,22 s |
| Um aviso aparece ou some | Sobe da borda e se dissolve; na espera, o anel da abertura gira |
| Um perfil entra, em Perfis ou Jogos | O cartão do jogo brilha uma vez, na cor de luz do perfil |
| A bateria carrega, com o Início aberto | O ícone se enche a partir do nível atual, que continua visível |

**As peças que deslizam** (`slide.rs`) são widgets próprios, porque os do iced não se
movem: a chave (`Switch`), a marca de uma escolha (`Marked`) e controles que se abrem
(`Reveal`, usado nos blocos de Perfis). Cada uma guarda onde está e pede quadros só
enquanto se move, sem passar pelo `update` do app. Paradas, são iguais às do iced.

- O estado do app nunca espera por uma animação: o que está na tela já vale, e uma
  mudança nova continua de onde a anterior estava.
- `MotionFrame` só existe enquanto algo se move. Parado, nada é redesenhado. A
  bateria aproveita os quadros que o Início já tem (`InputTick`).
- Com "reduzir movimento", ou com a janela fechada, tudo vai direto ao fim (`jump`).
- Não anime a página Teste, as barras dos gatilhos nem cada linha das listas: as duas
  primeiras mostram o controle como ele está, e as listas ficariam pesadas.

**As barras de áudio** têm um movimento próprio. A leitura chega a cada 66 ms, e a
barra caminha até ela: sobe rápido e desce um pouco mais devagar. O número ao lado
é a leitura, sem suavização.

- Parada a barra, o `MeterFrame` é desligado e nada é redesenhado.
- Com "reduzir movimento" no sistema (`reduced-motion` do portal), a barra vai
  direto ao valor.
- As barras dos gatilhos do controle **não** são suavizadas: mostram o controle
  como ele está, e suavizar pareceria atraso.

### Desfoque

`blur.rs` usa a conexão Wayland da própria janela e tenta, nesta ordem:
`ext_background_effect_v1` e `org_kde_kwin_blur`. Sem nenhum dos dois, o fundo
fica sólido. Os objetos nunca são destruídos: ao sair, o winit fecha a conexão
antes, e liberá-los depois disso derrubava o app.

## 8. Programas de linha de comando

### `ds5ctl`

Fala direto com o controle, sem o app. Serve para testar.

| Comando | Efeito |
|---|---|
| `info` | Nós encontrados, tipo de ligação, estado e bateria |
| `watch` | Botões, analógicos e gatilhos ao vivo |
| `lightbar R G B [BRILHO]` | Cor da barra, de 0 a 255 |
| `leds N` | LEDs de jogador, de 0 a 5 |
| `rumble DIREITO ESQUERDO [MS]` | Vibração; 500 ms por padrão |
| `trigger l2\|r2\|both MODO [P...]` | Efeito de gatilho |
| `preset l2\|r2\|both ID` | Aplica um preset |
| `presets` | Lista os presets |
| `reset` | Solta os gatilhos e para os motores |
| `dongle` | Firmware, formato, sinal e configuração |
| `dongle set CAMPO=VALOR... [--save]` | Muda a RAM do dongle; `--save` grava na flash |

### `ds5-profile`

```
ds5-profile [NOME] [--restore | --list] [--no-restore] [--no-hide] [-- COMANDO...]
```

Pede ao app que aplique o perfil, roda o jogo e pede `restore` quando ele
termina, inclusive com Ctrl+C. Conversa pela mesma porta UDP da ponte DSX, então
**o app precisa estar aberto com a ponte ligada**.

Se houver um controle virtual ativo, o jogo recebe
`SDL_GAMECONTROLLER_IGNORE_DEVICES`, para não ver o DualSense também. `--no-hide`
desliga isso.

### App

`ds5-haptics-manager --hidden` abre direto na bandeja. Abrir uma segunda vez só
mostra a janela da primeira.

## 9. Esconder o DualSense

No modo virtual, o jogo veria dois controles. Como o app e o jogo rodam com o
mesmo usuário, permissões comuns não os diferenciam. A solução usa um grupo do
qual o usuário **não** faz parte:

```
ds5-app ──pkexec──> ds5-hide-helper (root)
                      └─ põe os nós no grupo ds5hide

ds5-app ──executa──> ds5-open (setgid ds5hide)
                      └─ abre o nó e devolve o descritor (SCM_RIGHTS)
```

- **Nós escondidos:** o hidraw, o gamepad e os sensores de movimento. O touchpad
  e o conector de fone ficam visíveis.
- **Ajudante:** aceita só `hide`, `show` e `status`, sem nenhum caminho.
- **Quem já estava com o controle aberto**, como a Steam, o perde: permissão só
  vale para quem abre depois. O ajudante solta e prende de novo o driver do kernel
  (`unbind`/`bind`), como se o controle fosse desplugado por um instante, e os nós
  novos já nascem escondidos. A ligação não cai. Só acontece nos controles que
  outro programa segura (`hide::holders`), menos o app que pediu (`hide::lineage`).
- **Nesse segundo**, `Virtual::hold` mantém o controle virtual, com os botões
  soltos, e o monitoramento espera (`Service::hiding`), para não anunciar uma
  desconexão.
- **Ao mostrar**, o evento do udev é `add`, para os programas procurarem de novo.
- **`ds5-open`:** recebe um nome de dispositivo, nunca um caminho, e só entrega
  nós que estejam no grupo.
- **Regra udev:** fica em `/run`, então reiniciar o PC sempre desfaz. O número
  72 é necessário: a regra roda depois de `70-uaccess` e antes de
  `73-seat-late`.

`hide::decide` só esconde com um controle virtual **já funcionando**, e mostra
assim que o motivo acaba. Enquanto o controle dorme, ele continua escondido, para
o jogo não ver o DualSense a cada reconexão.

**Não é uma barreira de segurança.** Um programa feito para isso também pode
chamar o `ds5-open`.

## 10. Áudio e PipeWire

A integração vem do DS5Dongle. Quem a instala é o próprio app, em **Áudio >
Configurar automaticamente**, ou `./install.sh --audio`:

| Peça | Papel |
|---|---|
| `51-ds5dongle.conf` | Dá à saída o nome fixo `ds5_dongle_sink` e impede que ela vire a padrão |
| `ds5-haptics-loopback.service` | Copia o som do PC para AUX2/3 |
| `ds5-haptics-sources` | Decide qual saída é copiada |
| `ds5-haptics-ensure` | Conserta o perfil da placa e as ligações |
| `ds5-haptics-watchdog.timer` | Roda o conserto a cada 30 s |

**Conferir e configurar.** `audio_setup::Setup` leva os arquivos de `audio/`
dentro do binário (`include_str!`): mudou um deles, é preciso recompilar.

- `check` só lê. Confere os programas, o PipeWire e o WirePlumber, os arquivos, o
  temporizador, a saída de quatro canais e a ligação do loopback. A janela o
  chama a cada 10 s nas páginas Início, Áudio e Diagnóstico.
- `repair` muda só o que está errado. Reinicia o WirePlumber, o que corta o som
  por um instante, apenas se a regra mudou ou ainda não valeu.
- Arquivo diferente do da versão do app vira **atenção**, não problema, e antes
  de ser trocado é guardado como `.bak`.
- Tudo fica no `$HOME`, sem sudo. O que só o usuário resolve é explicado, e nada
  é alterado: programas faltando, WirePlumber anterior ao 0.5, PulseAudio no
  comando do som, ou o controle escolhido como saída padrão do PC.
- Os arquivos do pacote do DS5Dongle em `/usr` também valem.

**Isolar um app** para o loopback global e liga o som só daquele programa ao
controle. Tudo é validado antes de parar o loopback; se nenhuma ligação der
certo, ele é religado.

**Canais e dongle precisam combinar.** Ao conectar ou mudar o par, o app ajusta
`auto_haptics_enable` para Mista (1) quando o som não chegaria aos motores.

Os comandos externos passam pelo trait `Runner`, que os testes substituem.

**No Bluetooth do PC** o controle não é uma placa de som. `bt_haptics` grava a saída
do PC, ou um nó solto (`ds5-haptics-bluetooth`) ao qual só o app isolado é ligado,
passa o som pelo mesmo filtro do firmware do DS5Dongle (graves até 80 Hz, com os
impactos realçados) e envia ao controle. `service/bluetooth.rs` o liga e desliga
conforme o ajuste, a ligação e o app isolado. Em silêncio, para de enviar.

## 11. Protocolos

### Relatórios do controle

| Relatório | Sentido | Tamanho | Uso |
|---|---|---|---|
| `0x01` | entrada | corpo no byte 1 | Estado por USB e dongle |
| `0x31` | entrada | corpo no byte 2 | Estado por Bluetooth |
| `0x02` | saída | 48 bytes | Id e bloco de estado (47 bytes) |
| `0x31` | saída | 78 bytes | Bloco de estado, sequência e CRC32 |
| `0x32` | saída | 142 bytes | Vibração pelo som no Bluetooth: 32 quadros estéreo de 8 bits a 3 kHz, a cada 10,7 ms, e CRC32 |

O CRC do Bluetooth é calculado sobre o byte `0xA2` seguido do relatório.

As marcas da vibração, no byte 0 do bloco de estado e no byte 38:

| Marcas | Motores no relatório | O que o controle faz |
|---|---|---|
| byte 0: bit 1; byte 38: bit 2 | valores | Vibra, no modo novo (firmware 2.21 em diante) |
| byte 0: bits 0 e 1 | valores | Vibra, no modo antigo, 1,6 vez mais forte |
| byte 0: bit 0 | zero | Para, e o áudio volta aos atuadores |
| nenhuma | — | Para, e o áudio volta aos atuadores |
| byte 0: só o bit 1 | zero | Mantém a vibração que houver, mas o áudio não vibra |

O formato foi conferido em 24/12/2026 com o driver `hid-playstation` do Linux, o
SDL e o firmware do dongle, e medido em um DualSense no cabo e pelo DS5Dongle. O
Bluetooth do PC foi conferido só no código.

**Vibração do próprio jogo.** O app não sabe o que outro programa pediu, então usa
a última linha da tabela para não cortar essa vibração. `Service::settle_motors`
decide a cada volta do monitoramento:

| Ligação | Usa a marca |
|---|---|
| Cabo | Enquanto o app escreve sem parar (ponte DSX ou gatilhos por áudio) e nenhum som vai para os atuadores deste controle |
| Bluetooth | Sempre, menos com a vibração pelo som ligada |
| Dongle | Se o firmware avisa que entende (bit 2 das marcas do relatório `0xF9`) |

No dongle, isso pede a mudança de `tools/dongle/keep-motors.patch`, que se aplica
ao v0.7.2 com as correções de áudio deste projeto. Sem ela, um comando do app
corta a vibração do jogo. Medido em 24/12/2026 em um dongle com ela: 10 gatilhos e
5 cores não mudaram a vibração do jogo, e o som continuou a vibrar.

Compile o firmware com o GCC 13.2 e o newlib 4.4 (os do Ubuntu 24.04). O GCC 16.2
gera um código que ocupa 6 KB a mais da RAM do dongle, e com uns 9 KB a menos o
áudio já deixou de iniciar.

**Gravar um firmware pode apagar os ajustes do dongle.** Na gravação de
24/12/2026 eles voltaram ao padrão. A causa provável é o bloco que o SDK põe no
arquivo por causa de uma falha do RP2350 (E10): em uma memória de 4 MB, ele cai no
setor onde o firmware guarda os ajustes. O app guarda uma cópia sempre que eles
mudam. Se voltarem ao padrão, o Início e a página Dongle oferecem **Restaurar**.

Posições no corpo de entrada:

| Byte | Campo |
|---|---|
| 0–3 | Analógicos: LX, LY, RX, RY |
| 4, 5 | L2 e R2 |
| 6 | Sequência |
| 7 | Botões |
| 15, 21 | Giroscópio e acelerômetro |
| 32 | Touchpad |
| 52, 53 | Bateria e conexões |

### Efeitos de gatilho

| Modo | Parâmetros e limites |
|---|---|
| `off` | — |
| `feedback` | posição 0–9, força 1–8 |
| `weapon` | início 2–7, fim até 8, força 1–8 |
| `bow` | início 1–7, fim até 8, força 1–8, estalo 1–8 |
| `galloping` | início 0–8, fim até 9, pé 1 0–6, pé 2 até 7, frequência 1–7 |
| `machine` | início 1–8, fim até 9, forças A e B 0–7, frequência 1–255, período 0–255 |
| `vibration` | posição 0–9, amplitude 1–8, frequência 1–255 |
| `feedback-raw` | dez forças de 0–8, uma por posição |
| `vibration-raw` | dez amplitudes de 0–8 e a frequência |

O fim é sempre maior que o início.

### DS5Dongle

| Relatório | Uso |
|---|---|
| `0xF7` | Ler a configuração |
| `0xF8` | Versão do firmware |
| `0xF9` | Sinal (dBm) e marcas de áudio |
| `0xF6` `01` + dados | Escrever na RAM |
| `0xF6` `02` | Gravar na flash |
| `0xF6` `03` | Reconectar o USB |

Há três formatos, reconhecidos pelo tamanho da resposta:

| Formato | Bytes | Observação |
|---|---|---|
| V1 | 23 | Original |
| V2 | 26 | V1 e três campos no fim |
| V3 | 30 | Firmware v0.7.2; **não** é uma extensão do V2 |

No V3, `speaker_volume` deixou de ser dB e virou um byte de 0 a 127, e entraram
campos no meio. Gravar com o formato errado embaralha o dongle. Por isso o app
**recusa escrever sem ter lido antes**, e `translate` descarta o que não tem
equivalente.

Antes de gravar na flash, o app faz um backup e mantém os 10 mais recentes. Só
`polling_rate_mode` e `controller_mode` exigem reconexão.

### Ponte DSX

UDP em `127.0.0.1:6969`. Pacotes de outra máquina são descartados. Três formatos:

**JSON do DSX**, com os nomes em maiúscula ou minúscula:

```json
{"instructions": [{"type": 1, "parameters": [0, 2, 13, 0, 8]}]}
```

| `type` | Parâmetros |
|---|---|
| 1 | controle, gatilho (1 = L2, 2 = R2), modo, parâmetros do modo |
| 2 | controle, R, G, B, brilho opcional |
| 3 | controle, LED de jogador de 0 a 5 |
| 4 | Limiar do gatilho; aceito e ignorado |
| 5 | controle, motor esquerdo, motor direito (só clientes deste app; no DSX é o LED do microfone, com um parâmetro, e é ignorado) |
| 6 | controle, LED de jogador: 0 a 4 = jogadores 1 a 5, 5 = apagado |
| 7 | controle; solta tudo o que o jogo definiu e volta para o perfil ou os seus ajustes |

Só o controle de índice 0 é atendido.

**Texto:** `trigger r2 feedback 0 8`, `lightbar 255 0 0`, `profile NOME` e
`restore`.

**Binário V1:** `[lado, modo, p1, p2, p3]`.

A ponte guarda o estado **desejado** por canal e escreve só o que mudou, no
máximo a cada 40 ms. Jogos mandam dezenas de pacotes por segundo, quase todos
repetidos. Antes de escrever, já com o controle em mãos, ela confere se o comando
ainda vale: sem isso, um comando atrasado chegava depois de o perfil ser desfeito.

Sem nada a escrever, a thread que aplica dorme até um pacote mudar alguma coisa.
Enquanto um jogo mantém um efeito, ela só olha a cada 250 ms se o controle
reconectou, porque ninguém avisa a ponte disso. Quem mudar o estado precisa
marcar `State::changed` com o lock em mãos e depois acordá-la.

Quando o jogo sai, `Inner::take_back` devolve tudo de uma vez: para os motores e
reaplica luz, LEDs e gatilhos. Serve ao reset do DSX, ao perfil desfeito e à
ponte desligada.

## 12. Arquivos, configurações e variáveis

### Arquivos do usuário

| Caminho | Conteúdo |
|---|---|
| `~/.config/ds5_haptics_settings.json` | Ajustes |
| `~/.config/ds5_haptics_rules.json` | Perfis |
| `~/.config/ds5_haptics_steamgriddb.key` | A sua chave do SteamGridDB, legível só por você |
| `~/.cache/ds5-haptics-manager/covers/` | Capas baixadas; pode ser apagada |
| `~/.config/ds5_haptics_manager.log` | Registro; gira em 512 KB e guarda três antigos |
| `~/.config/ds5_dongle_backups/` | Cópias automáticas dos ajustes do dongle |
| `~/Downloads/ds5-dongle-*.json` | Configurações exportadas |
| `$XDG_RUNTIME_DIR/ds5-haptics-manager/virtual-pad` | Marca de controle virtual ativo |

São os mesmos arquivos do app Python. A gravação é atômica: arquivo temporário e
troca de nome.

### Ajustes

Cada campo inválido volta ao padrão sozinho, sem afetar os outros. Se o arquivo
sumir ou ficar ilegível com o app aberto, a próxima mudança grava os ajustes que
o app já tinha; o ilegível é copiado para `.bak-<data>`.

| Chave | Padrão | Valores |
|---|---|---|
| `udp_host`, `udp_port` | `127.0.0.1`, `6969` | Endereço da ponte |
| `dongle_sink_id` | nulo | Saída de áudio escolhida |
| `audio_role` | `haptics` | `speaker`, `haptics` |
| `lightbar_color` | `[89, 180, 250]` | RGB |
| `lightbar_brightness` | `100` | 0–100 |
| `lightbar_enabled`, `player_leds_enabled` | ligados | |
| `left_trigger`, `right_trigger` | `off` | Id de preset |
| `audio_dsp_enabled` | desligado | Calculado; não edite |
| `audio_dsp_manual` | desligado | Análise ligada em Diagnóstico |
| `audio_triggers_enabled` | desligado | |
| `audio_triggers_target` | `both` | `l2`, `r2`, `both` |
| `audio_triggers_mode` | `impact` | `impact`, `continuous` |
| `audio_triggers_sensitivity` | `50` | 0–100 |
| `audio_triggers_intensity` | `80` | 0–100 |
| `audio_bands_enabled` | desligado | Análise de frequência |
| `auto_haptic_gain_enabled` | desligado | |
| `haptic_anchor_*`, `haptic_user_*`, `haptic_last_*` | nulos | Memória do ganho automático; não edite |
| `notify_connect`, `notify_disconnect`, `notify_battery_on_connect`, `notify_battery`, `notify_sound` | ligados | |
| `virtual_mode` | `none` | `none`, `xbox360`, `ds4` |
| `hide_global` | desligado | Esconder o DualSense |
| `window_blur` | ligado | Fundo translúcido |
| `auto_profiles` | ligado | Acompanhar os jogos da Steam |
| `opening` | ligado | Animação ao abrir |

### Perfil

```json
{
  "ELDEN RING": {
    "lightbar": {"enabled": true, "color": [255, 200, 0], "brightness": 60},
    "triggers": {"L2": "hard", "R2": "weapon"},
    "player_leds": {"enabled": true},
    "audio_triggers": {"enabled": false, "target": "both", "mode": "impact",
                       "sensitivity": 50, "intensity": 80, "bands": false},
    "virtual_mode": "none",
    "udp": true,
    "dongle": {"enabled": false, "settings": {}}
  }
}
```

Se faltarem, luz e gatilhos vêm do perfil padrão (azul, gatilhos soltos); o resto
não muda nada. Um arquivo ilegível é copiado para
`.bak-<data>` e o app segue com os perfis que já tinha lido, sem apagar nada.

### Variáveis de ambiente

| Variável | Efeito |
|---|---|
| `DS5_UDP_HOST`, `DS5_UDP_PORT` | Endereço da ponte só nesta execução; nunca é salvo |
| `DS5_UDP_DEBUG` | Registra os pacotes recebidos em Eventos |
| `DS5_ASSETS` | Outra pasta de assets |
| `DS5_PAGE`, `DS5_TAB` | Página e aba iniciais; só em compilação de debug |
| `ICED_BACKEND` | Do iced: `wgpu` ou `tiny-skia` |

## 13. Threads e locks

| Thread | Função |
|---|---|
| principal | Interface |
| `ds5-monitor` | Conexão, bateria, esconderijo |
| `ds5-input` | Lê o controle; só enquanto alguém usa |
| `ds5-udp`, `ds5-udp-apply` | Recebe e aplica comandos DSX |
| `ds5-virtual` | Alimenta o controle virtual |
| `ds5-capture`, `ds5-dsp` | Grava e analisa o áudio |
| `ds5-haptic-gain` | Conversa com o dongle sem atrasar a análise |
| `ds5-notify`, `ds5-sound` | Notificações e sons, um de cada vez |
| `ds5-trigger-test` | Encerra o teste de gatilho |
| `ds5-games` | Acompanha os jogos que a Steam abre |
| `ds5-appearance` | Acompanha o tema do sistema |

### Ordem dos locks

Para não travar, pegue os locks sempre nesta ordem:

- `hiding` → `virtual_pad` → `inner`
- `bridge` → `inner` → estado interno da ponte
- `inner` → `DONGLE` → estado do ganho

Regras que já custaram um travamento:

- **Nunca espere o fim de uma thread segurando um lock que ela usa.** Tire o
  objeto do lock primeiro e só depois pare a thread.
- **Nunca faça D-Bus com `inner` travado.** Um serviço de notificações que não
  respondia congelava o app inteiro; por isso existe a `ds5-notify`.
- **Nada que pegue `inner` pode rodar com `DONGLE` travado.**

## 14. Instalador

| Modo | O que instala | Onde |
|---|---|---|
| (sem opção) | Três binários, assets, ícones e atalho | `~/.local` |
| `--autostart` | O mesmo, e abre na bandeja com a sessão | `~/.config/autostart` |
| `--audio` | Integração de áudio | `~/.config`, `~/.local/lib/ds5dongle` |
| `--uhid` | Regra udev e carga do módulo | `/etc` |
| `--hide` | Grupo, ajudante, `ds5-open` e política | `/usr/local/libexec`, `/usr/share/polkit-1` |

Sem `cargo`, usa os binários já compilados, se o código não mudou depois deles.

`--uninstall` mantém ajustes, perfis, registro e backups. Também não remove o
que foi instalado com sudo: use `--no-hide` e `--no-uhid`.

O nome do arquivo `.desktop` precisa ser igual ao `app_id` da janela, ou o
Wayland mostra um ícone genérico.

## 15. Compilar, testar e depurar

```bash
cargo build
```

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets
```

Os testes não precisam de controle. Os do serviço põem um arquivo no lugar dele
(`DualSense::attached`) e leem os relatórios escritos. O que precisa de PipeWire fica separado:

```bash
cargo test -p ds5-service --test live_audio -- --ignored
```

| Onde | O que cobre |
|---|---|
| `crates/ds5/src/*` | Relatórios, gatilhos, formatos do dongle, controles virtuais |
| `crates/ds5-service/src/*` | Ajustes, perfis, DSX, áudio, esconderijo |
| `tests/dsp_vectors.rs` | Compara a análise com resultados do app Python |
| `tests/live_audio.rs` | Captura real, em uma saída virtual |
| `crates/ds5-app/src/*` | Contraste, avisos, formulário do dongle |

### Exemplos sem janela

```bash
cargo run -p ds5-service --example headless 30
```

```bash
cargo run -p ds5-service --example virtual xbox360 30
```

```bash
cargo run -p ds5-service --example audio
```

### Arquivos gerados

| Script | Gera |
|---|---|
| `tools/logo.py` | Logo, ícones do app e da bandeja |
| `tools/controller_image.py` | Imagem do controle na página Início |
| `tools/dsp_vectors.py <pasta do app Python>` | Vetores de referência da análise |

### Dicas

- **Teste a aparência com `ICED_BACKEND=wgpu`.** O `tiny-skia` esconde defeitos
  de imagem e de transparência.
- **Para ver o que um jogo manda,** use `DS5_UDP_DEBUG=1` e abra Eventos.
- **Para separar app de hardware,** use o `ds5ctl`.

### Problemas comuns

| Sintoma | Causa provável |
|---|---|
| "Controle bloqueado" | Falta regra udev; instale `steam-devices` ou `game-devices-udev` |
| A versão nova não aparece | O app antigo segue na bandeja; use **Sair** |
| A ponte não sobe | Outro programa está na porta 6969 |
| O jogo vê dois controles | Ligue o esconderijo; se o jogo já estava aberto, reabra-o |
| O controle não vibra com o som | Em Áudio, veja **Configuração do PipeWire** |
| DualShock 4 indisponível | Rode `./install.sh --uhid` |
| A cor da luz muda sozinha | "Barra de luz mostra a bateria" está ligada no Dongle |
| A vibração corta uma vez por segundo | Dongle em 1000 Hz com vibração pelo som |

## 16. Limitações conhecidas

- **Perfil automático** só para jogos da Steam, e até 3 s depois de abrirem.
- **Teclado e leitor de tela.** Botões e interruptores do iced 0.13 não recebem
  foco pelo teclado.
- **Ganho automático** só no par AUX0/1 e ainda não testado em um dongle real.
- **Bluetooth do PC:** a vibração pelo som é enviada pelo app, em 8 bits e 3 kHz.
  O alto-falante e o microfone do controle não funcionam por ele.
- **Só um controle.** Com mais de um, vale o primeiro que estiver enviando dados.
- **Vibração do próprio jogo.** Um comando do app ainda a corta no dongle sem o
  firmware modificado e, no cabo, quando há som indo para os atuadores.
- **DualSense Edge.** Os quatro botões a mais não são lidos.
- **Desfoque** só em Wayland, com um compositor que o ofereça.
- **Só em português.** Os textos estão no código, sem sistema de tradução.

## 17. Créditos e licenças

O código do projeto é [MIT](../LICENSE).

Os dados de `assets/pcgamingwiki/` **não** são MIT: vêm do
[PCGamingWiki](https://www.pcgamingwiki.com), sob
[CC BY-NC-SA 3.0](https://creativecommons.org/licenses/by-nc-sa/3.0/), que pede
crédito, a mesma licença e nenhum uso comercial.

A lista completa, com autores e licenças, está nos
[créditos do README](../README.md#créditos). Por pasta:

| Material | Origem |
|---|---|
| `audio/` | [DS5Dongle](https://github.com/loteran/DS5Dongle); veja `audio/LICENSE-DS5Dongle` |
| `assets/controller/` | [dualsense-tester](https://github.com/daidr/dualsense-tester), MIT; veja `CREDITS.md` na pasta |
| `assets/gamepad-pack/` | [Gamepad Asset Pack](https://github.com/AL2009man/Gamepad-Asset-Pack), MIT; veja `CREDITS.md` na pasta |
| `assets/ds4/` | [ds4linux](https://github.com/PalashDalsaniya/ds4linux), MIT |
| `crates/ds5/src/haptics.rs` | Código próprio. O formato dos pacotes foi descoberto por Sdore, no [SAxense](https://apps.sdore.me/SAxense) |
| `crates/ds5-service/src/bt_haptics.rs` | Código próprio. O filtro segue o do firmware do [DS5Dongle](https://github.com/loteran/DS5Dongle), de loteran e awalol |
| `tools/dongle/` | Mudança no firmware do [DS5Dongle](https://github.com/loteran/DS5Dongle), MIT |
| `assets/linux/` | [ProtonDB](https://www.protondb.com), ODbL 1.0, e [GE-Proton](https://github.com/GloriousEggroll/proton-ge-custom); veja `LICENSE.md` na pasta |
| `assets/pcgamingwiki/` | [PCGamingWiki](https://www.pcgamingwiki.com), CC BY-NC-SA 3.0; veja `LICENSE.md` na pasta |
| `site/src/fontes/` | Adwaita Sans, do projeto GNOME, a partir da [Inter](https://github.com/rsms/inter); OFL 1.1, veja a licença na pasta |
| `assets/icons/ui/` | Lucide; veja `LICENSE-lucide` na pasta |
| `assets/sounds/` | Feito para este projeto, só com síntese (`tools/sound/`); MIT |

DualSense, DualShock e PlayStation são marcas da Sony, que não tem relação com este
projeto. O símbolo do PlayStation aparece só nos desenhos do controle.
