# Guia de uso

Do primeiro uso aos ajustes finos. Para instalar, siga os [passos da página inicial](./#instalar).

## Primeiro uso

1. Abra o **DS5 Haptics Manager** pelo menu.
2. Ligue o controle pelo cabo, pelo Bluetooth do PC ou pelo DS5Dongle. No Início, o desenho dele acende e mostra a bateria e o tipo de ligação.
3. Em **Controle**, escolha um preset para cada gatilho e a cor da luz. Tudo fica salvo na hora.

> Fechar a janela não encerra o app: ele continua na bandeja, cuidando do controle. Para encerrar, use **Sair** no ícone da bandeja.

Se aparecer **Controle bloqueado**, falta uma permissão do sistema. Instale o pacote `steam-devices` ou `game-devices-udev` da sua distribuição e reconecte o controle.

## Gatilhos

Em **Controle > Gatilhos**, cada gatilho tem o seu preset. Para ver como cada um resiste, use a [demonstração da página inicial](./#gatilhos).

![A página Controle, com o preset de cada gatilho e a chave dos gatilhos por áudio](img/gatilhos.png)

| Preset | Para quê |
|---|---|
| Normal | Como veio de fábrica, sem resistência |
| Suave, Médio, Firme, Muito firme | Resistência crescente |
| Arma, Arma leve | Um ponto de disparo que cede |
| Arco | A tensão aumenta ao puxar |
| Metralhadora, Galope, Vibração | O gatilho pulsa |

**Gatilhos por áudio** fazem o L2 e o R2 reagirem ao som. No modo **Impacto**, firmam a cada som forte, como um tiro. No **Contínuo**, seguem a intensidade, como num motor. Funciona em qualquer ligação.

Um jogo com gatilhos próprios fica com eles enquanto está aberto. Os seus voltam quando ele fecha, ou se você mudar um gatilho.

## Perfis por jogo

Um perfil guarda a luz, os LEDs, os gatilhos, os gatilhos por áudio, o modo do controle e, se você quiser, os ajustes do dongle.

1. Abra **Perfis** e escolha um jogo.
2. Clique em um bloco, como **Barra de luz**, e mude o que quiser ali mesmo.
3. Clique em **Criar perfil**.

![A página Perfis, com os gatilhos de um jogo abertos para ajuste](img/perfis.png)

O perfil entra sozinho em alguns segundos quando o jogo abre pela Steam, e sai quando ele fecha. Os seus ajustes gerais não mudam. Para sentir sem abrir o jogo, use **Aplicar agora**.

> Se o perfil troca o modo do controle e o jogo não percebe, aplique-o *antes* de o jogo abrir: copie a linha que aparece no fim do perfil e cole nas opções de lançamento do jogo, na Steam.

## Jogos

A página **Jogos** mostra o que cada jogo usa do DualSense. Os filtros no topo escolhem, por exemplo, só os que têm gatilhos adaptativos.

![A página Jogos, com os filtros e os recursos de um jogo](img/jogos.png)

Nos jogos com gatilhos ou haptics, a parte **No Linux** diz qual Proton usar e se o que rodou por último no seu PC serve. Para os haptics chegarem ao controle, desligue também o Steam Input nas propriedades do jogo, na Steam.

Os dados vêm do PCGamingWiki, da Steam, do GE-Proton e do ProtonDB. "Sem registro" quer dizer que ninguém anotou, e não que o jogo não tenha o recurso.

## Vibração pelo som

O app pode transformar o som do PC em vibração. Precisa do **cabo** ou do **DS5Dongle**: o Bluetooth do PC não leva som até o controle.

1. Abra **Áudio**. O app confere se o PipeWire está pronto.
2. Se faltar algo, clique em **Configurar automaticamente**.
3. Para usar o som de um programa só, escolha-o em **Isolar um app**.

É preciso o WirePlumber 0.5 ou mais novo. Pelo cabo, o som vai direto para os motores, sem filtro. Com o dongle, o firmware filtra os graves e ajusta a força.

## Modo do controle

Alguns jogos só entendem outros controles. Em **Controle > Modo**, o DualSense pode aparecer como:

- **DualSense:** o normal, com gatilhos, luz e vibração.
- **Xbox 360:** para jogos que só entendem XInput.
- **DualShock 4:** para jogos que só entendem o do PS4. Antes, rode `./install.sh --uhid`, que pede a senha de administrador.

> Se o jogo enxergar dois controles, rode `./install.sh --hide`, ligue **Esconder o DualSense dos outros programas** e reabra a Steam.

## DS5Dongle

A página **Dongle** lê e altera os ajustes do [DS5Dongle](https://github.com/loteran/DS5Dongle). Nada é gravado até você clicar em **Aplicar e salvar**.

O app guarda uma cópia sempre que os ajustes mudam. Se eles voltarem ao padrão, como pode acontecer ao gravar um firmware, aparece o botão **Restaurar**.

## Avisos e sons

Em **Configurações > Notificações**, escolha o que quer saber: controle conectado ou desconectado, bateria baixa e carga completa. O aviso de bateria sai abaixo de 30% e de novo aos 15%.

> O controle informa a bateria em degraus de dez, então o de 30% aparece quando ela chega a 25%.

## Problemas comuns

| O que acontece | O que fazer |
|---|---|
| Aparece "Controle bloqueado" | Instale `steam-devices` ou `game-devices-udev` e reconecte |
| A versão nova não aparece | O app antigo segue na bandeja; use **Sair** e abra de novo |
| O jogo vê dois controles | Ligue o esconderijo, explicado em [Modo do controle](#modo-do-controle), e reabra a Steam |
| Não vibra com o som | Em **Áudio**, veja a configuração do PipeWire. Pelo Bluetooth do PC não funciona. |
| DualShock 4 indisponível | Rode `./install.sh --uhid` |
| A cor da luz muda sozinha | Desligue "Barra de luz mostra a bateria" na página **Dongle** |
| A ponte DSX não liga | Outro programa está usando a porta 6969 |

Não resolveu? A página **Eventos** mostra o que o app fez. Copie as últimas linhas e [abra um aviso no GitHub]({{repositorio}}/issues).

## Atualizar e remover

Para atualizar, na pasta do projeto:

```bash
git pull && ./install.sh
```

Depois, saia do app pela bandeja e abra de novo.

Para remover o app e manter os seus ajustes e perfis:

```bash
./install.sh --uninstall
```

O que foi instalado com a senha de administrador sai com `./install.sh --no-hide` e `./install.sh --no-uhid`.
