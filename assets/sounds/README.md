# Sons

| Arquivo | Quando toca | Como é | Nome em `build.py` | LUFS |
|---|---|---|---|---|
| `connected.ogg` | O controle conecta | Duas notas que sobem | `pulso` | −16,6 |
| `disconnected.ogg` | O controle desconecta | As mesmas notas, descendo | `desconectado` | −18,6 |
| `battery-low.ogg` | Bateria abaixo de 30%, e de novo aos 15% | Uma nota repetida e outra que cai | `bateria_baixa` | −16,6 |
| `charged.ogg` | A carga termina | Três notas que sobem até a oitava | `carregado` | −17,6 |

Todos têm um toque grave por baixo de cada nota, como o dos motores do controle, e
duram até 0,8 s.

Foram feitos para este projeto, só com síntese: não usam gravações nem sons de
outros produtos, e seguem a licença do projeto (MIT). `tools/sound/build.py` os
descreve em camadas e diz como gerá-los de novo; lá há também duas alternativas
para o de conexão, `vidro` e `chegada`.

**Por que Ogg:** `pw-play` toca os arquivos, e o PipeWire já é necessário para o
app. Ele lê Ogg, FLAC e WAV, mas **não** MP3.

**Volume:** LUFS é a escala do volume percebido; média e pico não servem para
comparar arquivos de duração diferente. Para mudar, passe o valor no fim de
`tools/sound/encode.sh`.

**Por que o app toca em vez do serviço de notificações:** o `cosmic-notifications`
anuncia a capacidade `sound`, mas não toca nada. Já o Plasma toca. Por isso o arquivo
não vai na notificação, que pede silêncio (`suppress-sound`): com os dois tocando, o
som saía duplicado. As duas coisas foram medidas pelas conexões do PipeWire.
