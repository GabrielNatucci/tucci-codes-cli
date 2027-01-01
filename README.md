# Tucci codes CLI

Cliente de terminal **não oficial** para o [T3 Code](https://github.com/pingdotgg/t3code), escrito em Rust. Mostra as conversas do seu servidor T3 local com o status de cada uma, e permite abrir, criar, conversar, responder a pedidos do agente e usar um terminal do projeto, tudo pelo teclado.

O `tucci` é só uma interface: conversas, agentes e terminais são os do servidor T3. Não tem vínculo com a T3 Tools Inc.

## Requisitos

- Linux (testado) ou outro Unix. Windows não funciona.
- Rust 1.88 ou mais novo, para compilar.
- A fonte **JetBrainsMono Nerd Font Mono** selecionada no seu terminal, para os ícones. Veja [Fonte e ícones](#fonte-e-ícones). Sem ela, use `--icons unicode`.
- O `t3` oficial no `PATH`. Testado com `v0.1.18` e `v0.1.19-nightly.20261231.7085`; o protocolo é interno do T3 e pode mudar em outras versões.
- Um servidor T3 rodando nesta máquina, com ao menos um projeto e um provedor configurado.

## Instalar e rodar

```sh
cargo build --locked --release

# Em um terminal, se o T3 ainda não estiver rodando:
t3 serve

# Uma vez por projeto, se ele ainda não estiver no T3:
t3 project add /caminho/do/projeto

# Em outro terminal:
./target/release/tucci
```

Para instalar em `~/.cargo/bin`: `cargo install --locked --path .`

| Opção | Efeito |
| --- | --- |
| `--base-dir PASTA` | Pasta de dados do T3. Padrão: `$T3CODE_HOME` ou `~/.t3`. |
| `--t3-bin ARQUIVO` | Executável `t3` a usar. Padrão: `t3` do `PATH`. |
| `--runtime-mode MODO` | Permissões das conversas **criadas aqui**: `approval-required` (padrão), `auto-accept-edits`, `auto` ou `full-access`. |
| `--icons CONJUNTO` | `nerd` (padrão), com a fonte acima, ou `unicode`, para qualquer fonte. Também em `TUCCI_ICONS`; a opção tem prioridade. |
| `TUCCI_T3_TOKEN` (ambiente) | Usa este token em vez de emitir um. Ele não é renovado nem revogado pelo `tucci`. |

O padrão do próprio T3 é `full-access`; aqui é `approval-required`, para que nada seja liberado sem você pedir. Conversas que já existem mantêm o modo delas, mostrado no título da caixa de mensagem.

## Fonte e ícones

Os ícones padrão são caracteres de uso privado que só existem em fontes corrigidas pelo projeto [Nerd Fonts](https://www.nerdfonts.com) (versão 3 ou mais nova). A fonte necessária é a **JetBrainsMono Nerd Font Mono**:

- a JetBrains Mono comum **não** tem os ícones;
- o final **Mono** importa: nessa variante cada ícone ocupa uma célula. Em "JetBrainsMono Nerd Font", sem o final, os ícones são maiores e podem invadir a célula ao lado;
- Hack é outro tipo de letra. A "Hack Nerd Font" é um download separado e não é a fonte pedida aqui.

### Instalar no Linux

Precisa de `curl`, `tar`, `xz` e `fontconfig`. Instala só para o seu usuário:

```sh
pasta="${XDG_DATA_HOME:-$HOME/.local/share}/fonts/JetBrainsMonoNerdFont"
mkdir -p "$pasta"
curl -fL https://github.com/ryanoasis/nerd-fonts/releases/latest/download/JetBrainsMono.tar.xz |
  tar -xJ -C "$pasta"
fc-cache -f "$pasta"

# Deve listar "JetBrainsMono Nerd Font Mono":
fc-list : family | grep "JetBrainsMono Nerd Font Mono"
```

No Arch Linux, o pacote `ttf-jetbrains-mono-nerd` faz o mesmo.

### Selecionar no terminal

Instalar não basta: escolha a fonte no perfil do terminal e abra uma janela nova. Em alguns programas ela aparece com o nome curto, `JetBrainsMono NFM`.

| Terminal | Onde |
| --- | --- |
| GNOME Terminal | Preferências → perfil → Texto → Fonte personalizada |
| Konsole | Editar perfil atual → Aparência → Fonte |
| Alacritty (`alacritty.toml`) | `[font]` e, abaixo, `normal = { family = "JetBrainsMono Nerd Font Mono" }` |
| kitty (`kitty.conf`) | `font_family JetBrainsMono Nerd Font Mono` |
| Ghostty (`config`) | `font-family = JetBrainsMono Nerd Font Mono` |
| VS Code (`settings.json`) | `"terminal.integrated.fontFamily": "JetBrainsMono Nerd Font Mono"` |

**Por SSH**, quem desenha as letras é o terminal da máquina em que você está. Instale e selecione a fonte **nela**, não no servidor onde o `tucci` roda. O mesmo vale para tmux e contêineres.

Para conferir, este comando deve mostrar uma pasta, um balão e um robô:

```sh
printf '\357\201\273  \357\203\245  \356\254\210\n'
```

### Sem Nerd Font

Se aparecerem quadrados ou espaços vazios, ou se não puder trocar a fonte (como no console do Linux, sem interface gráfica), use os símbolos comuns:

```sh
tucci --icons unicode
# ou sempre, no ~/.bashrc ou equivalente da máquina onde o tucci roda:
export TUCCI_ICONS=unicode
```

O `tucci` não tem como descobrir a fonte do seu terminal, então a troca não é automática. Os dois conjuntos mostram os mesmos textos, e nenhum ícone diz algo que não esteja também escrito, exceto o alfinete (`^` sem Nerd Font) das conversas fixadas e a pasta aberta ou fechada (`▾` e `▸`) dos projetos. O que o shell desenha no painel do terminal não muda com esta opção.

## Teclas

O modo atual aparece no canto inferior esquerdo.

**NORMAL**

| Tecla | Ação |
| --- | --- |
| `Ctrl+h` `Ctrl+j` `Ctrl+k` `Ctrl+l` | Move o foco entre os painéis |
| `j` `k` ou setas | Move a seleção na lista; rola a conversa ou o terminal |
| `g` `G`, `Ctrl+d` `Ctrl+u`, `PageDown` `PageUp` | Início, fim, meia página |
| `h` `l` ou setas | Na lista: `h` vai ao projeto e, nele, recolhe; `l` expande e depois vai à primeira conversa |
| `Enter` | Na lista, abre a conversa |
| `n` | Nova conversa no projeto selecionado |
| `i` | Escreve (na conversa, na resposta ou no terminal, conforme o foco) |
| `a` | Vai para o pedido pendente da conversa |
| `Ctrl+t` | Mostra ou esconde o terminal da conversa |
| `q` | Sai (`Ctrl+c` não encerra o `tucci`) |

**INSERÇÃO**: `Enter` envia, `Alt+Enter` quebra a linha, `Esc` volta ao NORMAL. Uma mensagem enviada enquanto o agente trabalha entra na fila do T3 e aparece como "na fila".

**Pedido pendente**: `j`/`k` escolhe, `Espaço` marca, `i` escreve uma resposta livre quando a pergunta permite, `Enter` confirma. Nada vem marcado: `Enter` sozinho não aprova nada.

**TERMINAL**: todas as teclas vão para o shell, inclusive `Esc`, `Ctrl+c`, `Ctrl+d` e `Ctrl+h/j/k/l`. As exceções são `Ctrl+]`, que volta ao NORMAL, e `Ctrl+t`, que esconde o painel sem encerrar o shell. Depois de um `exit`, `i` abre outro shell.

Se o seu terminal ou tmux já usa `Ctrl+h/j/k/l`, a tecla não chega ao `tucci`. Em terminais antigos, `Ctrl+h` pode ser igual a Backspace.

## Aparência

Os ícones marcam projetos, conversas, estados, quem fala e cada painel; veja [Fonte e ícones](#fonte-e-ícones). As cores são as do Tokyo Night (variante *night*). Com `COLORTERM=truecolor` ou `24bit` elas saem em 24 bits; sem isso, nas mais próximas da paleta de 256 cores. Se as cores parecerem aproximadas por SSH ou no tmux, exporte `COLORTERM=truecolor`. Com `NO_COLOR`, seleção, papéis e estados continuam marcados por símbolos. O painel do terminal mantém as cores do seu próprio terminal.

A borda do painel em foco é azul no NORMAL e verde na INSERÇÃO, e o rodapé mostra o modo, o painel e as teclas que valem ali. O status da conversa aberta fica no canto do título, e a borda de baixo avisa quando há texto abaixo do que está na tela.

As mensagens são desenhadas como Markdown (CommonMark e GFM):

- títulos, negrito, itálico, riscado, código, listas aninhadas, tarefas, citações e avisos (`[!NOTE]`);
- blocos de código com a linguagem na moldura, sem realce de sintaxe. `┆` marca a continuação de uma linha que não coube;
- tabelas alinhadas. Quando não cabem lado a lado, cada linha vira uma lista `coluna: valor`;
- links só com o texto, **sem o destino** (veja-o no T3). Endereços escritos por extenso aparecem inteiros;
- HTML aparece como foi escrito, exceto `<br>`, que quebra a linha.

Nas suas mensagens, cada quebra de linha é mantida, como no T3. Enquanto uma resposta chega, a marcação ainda aberta é fechada só na tela, para não piscar. Comandos e pedidos de aprovação nunca são formatados: aparecem exatamente como são.

## Status das conversas

A ordem de prioridade é a da barra lateral do T3. Vale o primeiro que se aplica:

1. aprovação pendente
2. aguarda resposta / precisa de você
3. pedido de convidado
4. conectando, reconectando ou offline (só em conversas em atividade)
5. preparando, trabalhando, limite de uso, em espera ou falhou, conforme a execução
6. plano pronto
7. concluído (ainda não lido)
8. ocioso, sem rótulo

Pedidos de subagentes aparecem na conversa principal. Um projeto recolhido mostra o status mais urgente das suas conversas.

## Como funciona

- **Endereço:** lido de `<base-dir>/userdata/server-runtime.json`, escrito pelo servidor.
- **Sessão:** `t3 auth session issue` emite um token de 12 h só com `orchestration:read`, `orchestration:operate`, `terminal:read` e `terminal:operate`. Ele fica na memória e é revogado na saída.
- **Transporte:** o WebSocket do próprio T3 (`/ws?orchestrationProtocol=2`, Effect RPC em JSON), com o token no cabeçalho `Authorization`.
- **Ao vivo:** `orchestration.subscribeShell`, `orchestration.subscribeThread`, `subscribeServerConfig` e `terminal.attach`, sem polling.
- **Ações:** `orchestration.launchThread`, `orchestration.dispatchCommand` e `terminal.write`, `resize` e `close`.
- **Queda de conexão:** tenta de novo a cada 2 s. Um comando sem confirmação é reenviado com o mesmo `commandId`, que o T3 não executa duas vezes.

## Segurança

- O token só é enviado por `http` a endereços de loopback. Outros são recusados.
- Nenhuma aprovação é automática. O texto a aprovar mostra caracteres invisíveis como `<U+XXXX>`.
- Sequências de controle em títulos, mensagens e pedidos são removidas antes de desenhar, e de novo depois de interpretar o Markdown, que poderia recriá-las com entidades como `&#27;`. Links não geram sequências OSC 8. A saída do shell passa por um emulador, então não altera título, área de transferência ou tela do seu terminal.
- Com `SIGTERM`, `SIGHUP` ou `SIGINT` o `tucci` também restaura a tela, fecha seus shells e revoga o token. Com `SIGKILL` isso não acontece: o token vale até expirar. Para revogar antes, use `t3 auth session list` e `t3 auth session revoke <id>`.

## Limites

- Só o servidor T3 local; não há ambientes remotos nem HTTPS.
- Só o histórico que o T3 envia ao abrir a conversa. O restante deve ser visto no T3.
- O texto do agente chega como o servidor o entrega. Na configuração padrão testada, a resposta aparece inteira ao terminar.
- Conversas arquivadas, apagadas, de subagentes, laterais e de etapas de workflow não aparecem na lista. As adiadas aparecem como as outras.
- As encerradas (o T3 encerra sozinho as paradas há dias) ficam no fim do projeto, esmaecidas. Não há uma seção separada para elas, como no app.
- Projetos recolhidos voltam a abrir quando o `tucci` reinicia.
- Uma conversa nova usa a pasta do projeto (sem worktree), o modelo padrão do projeto ou do primeiro provedor pronto, e a primeira linha como título.
- Não há anexos, troca de modelo, interrupção do agente, nem renomear ou arquivar.
- Pedidos de segredo, link ou ferramenta dinâmica são mostrados, mas precisam ser respondidos no T3.
- Abrir uma conversa a marca como lida no T3.
- O terminal é básico: um por conversa, sem mouse. Pertence ao `tucci`, não aos terminais abertos no app, e é encerrado na saída. Teclas digitadas sem conexão são descartadas, com aviso.

## Testes

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
```

Os testes de ponta a ponta rodam o binário em um pseudoterminal contra o `t3` instalado. Cada um cria um servidor em loopback, com `HOME` e dados temporários, sem tocar no seu `~/.t3`. Precisam de Python 3. O provedor é um roteiro (`tests/fixtures/fake_codex.py`), então nenhum modelo é chamado:

```sh
cargo test --locked --test live_t3 -- --ignored --test-threads=1
```

Use `TUCCI_T3_BIN=/caminho/do/t3` para testar outro executável.

## Créditos

As regras de status e de organização da lista foram portadas do T3 Code (MIT, © 2026 T3 Tools Inc.).

A aparência se inspira em projetos de código aberto. Da paleta vieram os valores das cores; dos outros, só ideias, sem código copiado:

- [folke/tokyonight.nvim](https://github.com/folke/tokyonight.nvim) (Apache-2.0): a paleta *night* e as cores de títulos, código e listas.
- [Glow](https://github.com/charmbracelet/glow) e [Glamour](https://github.com/charmbracelet/glamour) (MIT, © Charmbracelet, Inc): a leitura de Markdown no terminal e o estilo `tokyo-night`.
- [OpenCode](https://github.com/sst/opencode) (MIT, © 2025 opencode): a mensagem do usuário em um bloco com barra colorida e a resposta solta.

Os códigos dos ícones são os do [Nerd Fonts](https://github.com/ryanoasis/nerd-fonts) (MIT), que reúne o Font Awesome e os Codicons. Nenhuma fonte é distribuída com o `tucci`.

O Markdown é interpretado pelo [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (MIT).
