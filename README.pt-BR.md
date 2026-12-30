<div align="center">

# 🖱️ mousectl

**GUI + CLI nativos para Linux que configuram a *memória interna* de mouses gamer — sem nuvem, sem Windows, sem serviço pesado em segundo plano.**

[🇺🇸 Read in English (README.md)](README.md)

![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-udev%20%2B%20hidraw-FCC624?logo=linux&logoColor=black)
![HID++ 2.0](https://img.shields.io/badge/protocolo-HID%2B%2B%202.0-00B8FC)
![Logitech G203 LIGHTSYNC](https://img.shields.io/badge/Logitech-G203%20LIGHTSYNC-00C8FF?logo=logitech&logoColor=white)
![Fantech Phantom II VX6](https://img.shields.io/badge/Fantech-Phantom%20II%20VX6-E4002B)
![Attack Shark X11](https://img.shields.io/badge/Attack%20Shark-X11%20(novo%2C%20experimental)-FF8C00)
![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)

</div>

---

## 📚 Índice

[Visão geral](#-visão-geral) · [Mouses suportados](#-mouses-suportados) · [Recursos](#-recursos) · [Interface gráfica](#-interface-gráfica) · [Arquitetura RGB dual-memory](#-rgb-lightsync--arquitetura-dual-memory) · [Instalação](#-instalação) · [Uso](#-guia-de-uso) · [Arquitetura](#-arquitetura) · [Como a restauração funciona](#-como-a-restauração-funciona-udev--guard) · [Solução de problemas](#-solução-de-problemas) · [Roadmap](#-roadmap) · [Aviso & Licença](#-aviso-legal--licença)

## ✨ Visão geral

> 🆕 **Novidade:** suporte ao [Attack Shark X11](#-attack-shark-x11-experimental) (cabo USB e receptor 2.4 GHz), ainda experimental.

O `mousectl` fala direto com o mouse por `/dev/hidraw*` (HID++ 2.0 ou o protocolo do próprio fabricante) e grava as configurações na **memória não-volátil do próprio mouse**.
DPI, polling rate, botões e iluminação continuam valendo em qualquer computador — com ou sem o `mousectl` rodando.

- 🖱️ **Multi-dispositivo**: Logitech **G203 LIGHTSYNC**, Fantech **Phantom II VX6** e **Attack Shark X11** atrás de uma única trait `MouseDriver` — escolhidos automaticamente na barra lateral da GUI, ou com `--device` na CLI.
- 🎛️ **Interface gráfica** (egui, X11 + Wayland) no estilo G HUB — abas Desempenho, Atribuições, Iluminação e Memória/Perfis — com um **desenho vetorial exclusivo de cada mouse** e prévia animada do LED em tempo real.
- ⌨️ **CLI completa** para scripts e uso sem interface.
- 🔌 **Plugou, restaurou**: uma regra udev reaplica o último perfil a cada conexão (≈ 0,2 s depois que o mouse responde).
- 🦀 Escrito em Rust; do lado do dispositivo a única dependência em tempo de execução é o `hidraw` do kernel.

## 🖱️ Mouses suportados

| Mouse | ID USB | Protocolo | Situação |
|---|---|---|---|
| **Logitech G203 LIGHTSYNC** | `046d:c092` | HID++ 2.0 (flash `0x8100`, EEPROM `0x8071`, zonas `0x8081`) | ✅ Testado (firmware `U173.02_B0008`, CachyOS + KDE Plasma) |
| **Fantech Phantom II VX6** | `30fa:1040` | Chip "Instant", HID Feature report ID 7 ([notas do protocolo](docs/FANTECH_VX6_PROTOCOL.md)) | ✅ Testado em hardware (LED apagado/efeitos conferidos a olho; DPI/botões por read-back) |
| 🆕 **Attack Shark X11** | `1d57:fa55` (cabo), `1d57:fa60` (2.4 GHz) | HID Feature reports do fabricante ([notas do protocolo](docs/ATTACKSHARK_X11_PROTOCOL.md)) | 🧪 Experimental: verificado em parte pelo 2.4 GHz; gravação pelo cabo não testada |
| Logitech G102/G203 *Prodigy* | `046d:c084` | HID++ 2.0 (via `0x8070`) | ⚠️ Previsto, **não testado** |

Detalhes do [VX6](#-fantech-phantom-ii-vx6-30fa1040) e do [X11](#-attack-shark-x11-experimental) nas seções próprias mais abaixo.

## 🚀 Recursos

A tabela abaixo descreve o Logitech G203; os limites do VX6 e do X11 estão nas seções próprias.

| Área | O que dá para fazer |
|---|---|
| **DPI** | Até **5 estágios** (200–8000 DPI), estágio padrão, estágio de **DPI Shift**, ao vivo (`--no-persist`) ou gravado no mouse |
| **Polling rate** | 125 / 250 / 500 / 1000 Hz, gravado na memória interna |
| **Botões** | Remapeia os 6 botões: botões do mouse, atalhos de teclado, teclas de mídia, funções especiais (ex.: troca de DPI) e **macros** |
| **G-Shift** | Segunda camada de botões, independente |
| **Perfis internos** | Lê/grava slots de perfil na flash `0x8100` (até 5 slots, limitado ao que o dispositivo informa — o G203 testado expõe 1 perfil gravável) e alterna entre eles |
| **RGB** | `Off`, `Fixed`, `Breathing`, `Cycle`, `ColorWave` gravados no mouse + **3 Zonas** (esquerda / centro / direita) + iluminação em repouso (idle/economia) configurável |
| **Prévia ao vivo** | Prévia RGB a ~30 FPS na GUI sem tocar na flash |
| **Biblioteca local** | Perfis nomeados em `~/.config/mousectl/profiles.toml`, importação/exportação `.toml` |
| **Restauração** | `--restore-last` reaplica o último perfil salvo; `--guard` mantém as 3 Zonas ativas |

## 🖼️ Interface gráfica

`mousectl` (sem argumentos) abre a GUI. A barra lateral começa com um **card do mouse** (selo do fabricante, modelo, `VID:PID`, status da conexão);
com dois ou mais mouses conectados ele vira um seletor e a troca é instantânea (o USB é re-escaneado a cada poucos segundos). O restante se adapta ao mouse selecionado
pelas capacidades do driver (`DriverCaps`): um controle que o hardware não tem simplesmente não aparece.

- **Desenho vetorial por modelo** (`src/ui/art.rs`): silhueta própria para cada mouse — G203 com a faixa de LED em "U" de 3 zonas e o logo `G`; VX6 com faixas de LED laterais, emblema hexagonal da Fantech e contorno mais agressivo; o X11 também tem desenho próprio.
- **Prévia animada do LED** (`src/ui/led_sim.rs`, ~60 FPS, sem acesso ao hardware): o desenho renderiza o efeito escolhido em tempo real — G203: Off / Fixed / Breathing / Cycle / ColorWave / 3 Zonas; VX6: *Mute* e os efeitos nativos (Neon, Flicker, Star Trek, Water, Enraptured, …) respeitando velocidade 0–6, brilho 0–7 e a máscara de cores. Com a *Pré-visualização* no hardware ativa (G203), o desenho usa o mesmo relógio dos quadros enviados ao mouse, ficando sincronizado com o LED físico. As cores da paleta do VX6 são aproximadas: o protocolo não as expõe.
- **Interativa entre abas**: *Desempenho* destaca o estágio de DPI ativo (S1…S5 / S6) com anel e selo no desenho; *Atribuições* acende o botão sob o cursor/selecionado no desenho e mostra a ação mapeada (e a camada G-Shift no G203).
- **Aba Memória & Perfis por modelo**: G203 — slots internos; X11 — só o modo onboard (sem slots para alternar); VX6 — perfil ativo, estado dos backups automáticos (`~/.config/mousectl/vx6-backup-*.bin`) e botões de **exportar / importar / restaurar** backups `.bin` (cabeçalho validado antes de gravar, confirmação antes de restaurar, resultado conferido por leitura).

| Aba | Para quê |
|---|---|
| **Desempenho** | Estágios de DPI, estágio padrão/shift, polling rate · X11: angle snap, ripple control, debounce, tempos de suspensão, padrão de fábrica, nível de bateria |
| **Atribuições** | Remapeamento de botões, camada G-Shift (G203), macros (G203, X11) · X11: funções do fabricante |
| **Iluminação** | G203: todos os modos RGB, 3 Zonas, iluminação idle, prévia no hardware · VX6: efeitos nativos, velocidade, brilho, cores · X11: 7 efeitos, cor, velocidade, brilho |
| **Memória / Perfis** | G203: slots internos · VX6: perfil ativo + backups `.bin` · todos: biblioteca local de perfis, importar/exportar `.toml` |

## 💡 RGB LIGHTSYNC — arquitetura dual-memory

O G203 LIGHTSYNC tem **duas memórias não-voláteis independentes** mais uma sobreposição na RAM volátil. O `mousectl` mantém as três consistentes.

| Memória | Feature HID++ | Guarda | Persistência |
|---|---|---|---|
| 🗂️ **Perfis onboard** | `0x8100` (OnboardProfiles, layout *Harpy*, setores de 255 bytes: `0x0000` diretório + `0x0001…` perfis) | Tabela de DPI, DPI shift, polling rate, botões, G-Shift, macros e os blocos RGB `0xD0…0xFB` (ativo + idle) | ✅ Flash — sobrevive ao desconectar o cabo |
| 💾 **EEPROM de RGB** | `0x8071` (RGBEffects v0), `SetRGBClusterEffect` (`func 0x01`) com flags `0x03` (ativo, NV) e `0x07` (idle / economia, NV) | O efeito que o mouse executa **sozinho no boot USB** nos 5 modos nativos | ✅ EEPROM (`persistency_caps = 0x01`) |
| ⚡ **Overlay 3 Zonas** | `0x8081` (PerKeyLightingV2: `func 0x02` zonas + `func 0x07` FrameEnd) com `0x8071` `ManageSWControl` (`func 0x05`) = `0x03` (`CLUSTERS \| POWER_MODES`) | Três cores independentes (esquerda / centro / direita) | ❌ **RAM volátil** — perdida em qualquer reset do MCU |

### Os cinco modos nativos

`Off`, `Fixed`, `Breathing`, `Cycle` e `ColorWave` são gravados **nas duas** memórias (`0x8100` e EEPROM `0x8071`) com o mesmo registro
de 11 bytes `[effect_id, data[0..10]]`. Os IDs são os que o próprio dispositivo anuncia na tabela de efeitos do `0x8071`
(`0x00`, `0x01`, `0x03`, `0x04`, `0x0A`). Como o mouse os executa a partir da própria EEPROM, **não precisam de nenhum software no host**.

### O modo 3 Zonas

O hardware não tem um efeito persistente nativo de 3 zonas. Por isso o `mousectl` grava nativamente um **fallback** (uma cor `Fixed`: a do centro, ou a primeira não-preta)
e desenha o quadro real de 3 zonas por cima via `0x8081`, mantendo o controle por software do `0x8071` com flags `0x03`
(assim a lógica de idle/economia do firmware não sobrescreve os LEDs). O mouse permanece em **modo Onboard**, então DPI e botões
internos continuam funcionando — o modo Host desanexaria o perfil onboard, e por isso **não** é usado.

Como esse overlay vive na RAM, ele precisa ser reaplicado a cada ciclo de energia. Esse é o papel do `--restore-last --guard` (veja abaixo).

```text
                 ┌────────────────────────────── mouse ──────────────────────────────┐
 mousectl ──────►│ 0x8100 Flash   : DPI · rate · botões · G-Shift · blocos RGB   (NV) │
 (HID++ 2.0)     │ 0x8071 EEPROM  : efeito nativo executado no boot USB          (NV) │
                 │ 0x8081 + SW=3  : quadro de 3 Zonas por cima dos anteriores   (RAM) │
                 └────────────────────────────────────────────────────────────────────┘
```

## 📦 Instalação

**Requisitos:** toolchain Rust estável recente ([rustup](https://rustup.rs)), `systemd`/`udev` e a pilha OpenGL do seu desktop para a GUI.

### Rápida (recomendada)

```bash
git clone https://github.com/wilianlimasantos/mousectl.git mousectl && cd mousectl
./install.sh            # compila + binário + regra udev + atalho (sudo só para arquivos de sistema)
```

`./install.sh --no-build` reaproveita um build existente; `./install.sh --uninstall` remove tudo que ele instalou (seus perfis são mantidos).

### Manual

```bash
cargo build --release
sudo install -Dm755 target/release/mousectl /usr/local/bin/mousectl
sudo install -Dm644 data/70-mousectl.rules /etc/udev/rules.d/70-mousectl.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=usb --subsystem-match=hidraw --action=change
sudo udevadm settle
# atalho + ícone (opcional, escopo do usuário)
install -Dm644 data/mousectl.desktop ~/.local/share/applications/mousectl.desktop
install -Dm644 data/mousectl.svg     ~/.local/share/icons/hicolor/scalable/apps/mousectl.svg
```

Depois **desconecte e reconecte o mouse uma vez**. A regra (`data/70-mousectl.rules`) faz três coisas:

1. 🔓 `MODE="0666"` + `TAG+="uaccess"` — acesso sem root aos nós `hidraw` do mouse;
2. 🔋 força o `power/control=on` do USB — sem autosuspend (um ciclo de suspensão apagaria o overlay de 3 Zonas);
3. 🔁 executa `mousectl --restore-last --guard` **uma única vez** por conexão, só na interface HID++.

> O binário precisa estar em `/usr/local/bin/mousectl` (ou edite o caminho na regra).
> `mousectl udev-rules` imprime a regra exata embutida no seu build.

## 🧰 Guia de uso

### GUI

```bash
mousectl            # ou abra "mousectl" no menu de aplicativos
```

Veja [Interface gráfica](#-interface-gráfica) para o que cada aba faz.

### CLI

| Comando | O que faz |
|---|---|
| `mousectl list` | Mouses detectados e interfaces HID |
| `mousectl info` | Estado ao vivo + perfil gravado, decodificado |
| `mousectl dpi [VALOR] [--slot N] [--stages a,b,c] [--default-slot N] [--no-persist]` | Valor de DPI / tabela de estágios |
| `mousectl rate <125\|250\|500\|1000>` | Polling rate |
| `mousectl rgb off\|fixed\|breathing\|cycle\|wave\|three-zone` | Iluminação do G203 (`--no-persist` = temporário) |
| `mousectl rgb native --mode … --speed 0-6 --brightness 0-7 [--color-mask 1-127]` | Efeitos nativos do VX6 (`off` = Mute) |
| `mousectl mode onboard\|host` | Memória interna vs controle pelo software host (G203) |
| `mousectl power` / `sensor` / `battery` / `buttons` / `reset` | Attack Shark X11 ([exemplos](#-attack-shark-x11-experimental)) |
| `mousectl udev-rules` | Imprime a regra udev embutida |
| `mousectl --restore-last [--guard] [--resync-nv] [--profile-file CAMINHO]` | Reaplica o último perfil Logitech salvo (o que o udev executa) |
| `--device g203\|vx6\|x11\|VID:PID\|#N`, `--vid`, `--pid` | Global: escolhe um entre vários mouses conectados |

Exemplos:

```bash
mousectl list                                   # mouses detectados e interfaces HID
mousectl info                                   # estado ao vivo + perfil gravado

# DPI
mousectl dpi 800                                # estágio ativo, gravado no mouse
mousectl dpi 1600 --slot 2                      # um estágio específico
mousectl dpi --stages 400,800,1600,3200 --default-slot 1
mousectl dpi 1200 --no-persist                  # temporário, nada é gravado na flash

# Polling rate
mousectl rate 1000                              # 125 | 250 | 500 | 1000

# RGB (gravado no mouse; use --no-persist para prévia temporária)
mousectl rgb off
mousectl rgb fixed 00ffff
mousectl rgb breathing ff0080 --period 4000 --brightness 100
mousectl rgb cycle --period 5000 --brightness 100
mousectl rgb wave --period 5000 --brightness 100 --direction 1   # 1 horiz · 2 vert · 3 centro-fora · 6 horiz-inv
mousectl rgb three-zone 00c8ff ffffff ff3b00    # esquerda centro direita

# Modo de memória
mousectl mode onboard                           # usa o perfil gravado no mouse (normal)
mousectl mode host                              # entrega o controle ao software do host

# udev / restauração
mousectl udev-rules                             # imprime a regra udev
mousectl --restore-last                         # reaplica o last_profile.toml uma vez
mousectl --restore-last --guard                 # ...e mantém o overlay de 3 Zonas (o que o udev executa)
mousectl --restore-last --resync-nv             # também regrava a EEPROM 0x8071 (lento, raramente necessário)
```

Filtros globais: `--vid 046d --pid c092`, ou `--device g203|vx6|x11|VID:PID|#N` para escolher entre vários mouses conectados. Toda escrita bem-sucedida do Logitech pela CLI/GUI também atualiza
`~/.config/mousectl/last_profile.toml`, que é o que a restauração lê.

> ℹ️ Os perfis nomeados são gerenciados pela GUI (aba **Memória / Perfis**); ainda não existe o subcomando `profile`.

## 🖱️ Fantech Phantom II VX6 (`30fa:1040`)

Segundo mouse suportado, pela mesma trait `MouseDriver`. Usa o protocolo proprietário do chip
"Instant" (HID **Feature report ID 7** na interface 1), obtido por engenharia reversa do software do
fabricante — layout completo dos pacotes em [`docs/FANTECH_VX6_PROTOCOL.md`](docs/FANTECH_VX6_PROTOCOL.md).
As configurações vão direto para a flash do mouse (não existe um passo "salvar" separado), depois de um
backup automático (`~/.config/mousectl/vx6-backup-*.bin`) e com verificação por releitura.

| Área | Suporte |
|---|---|
| **DPI** | Até 6 estágios com máscara de habilitação + estágio ativo; 300 DPI por código do sensor (300–7200; escala derivada da UI do fabricante, sem medição com régua) |
| **Polling** | Código 125/250/500/1000 gravado; o mouse é USB 1.1 low-speed (endpoint de 10 ms), então o efeito não é observável |
| **Botões** | Remapeamento de Esquerdo / Direito / Meio / Voltar / Avançar pela GUI; demais slots preservados |
| **LED** | 13 efeitos do fabricante + **desligado** (`rgb off` / `rgb native --mode off`; o "Mute" do fabricante = speed 7), velocidade 0-6, brilho 0-7 (`rgb native --mode … --speed … --brightness …`); o protocolo não tem cor RGB livre |
| **Fora do protocolo** | Debounce, LOD (nada a configurar) |

```bash
mousectl list                                    # os dois mouses, em ordem
mousectl --device vx6 info                       # memória decodificada (DPI, botões, LED, backups)
mousectl --device vx6 dpi --stages 600,1200,2400,3600 --default-slot 1
mousectl --device vx6 dpi 4800 --slot 4
mousectl --device vx6 rate 500
mousectl --device vx6 rgb native --mode neon --speed 3 --brightness 7
mousectl --device 30fa:1040 info                 # VID:PID explícito; também: --device g203 | --device '#2'
```

A GUI se adapta ao VX6 (só os efeitos de LED reais, 6 estágios de DPI, 5 botões simples — sem 3 Zonas, seletor de cor, prévia `0x8081`, modo inativo ou G-Shift) e a aba Memória gerencia os backups da memória bruta (exportar / importar / restaurar `.bin`). O snapshot de
restauração do Logitech (`last_profile.toml`) e a regra udev de restore **nunca** são tocados pelo VX6.

## 🦈 Attack Shark X11 (experimental)

Cabo USB (`1d57:fa55`) e receptor 2.4 GHz (`1d57:fa60`), CLI e GUI. O protocolo vem da análise
estática do programa do fabricante. Pelo dongle 2.4 GHz, DPI, modo de luz, polling, debounce, angle snap,
ripple control e o mapa de botões já foram gravados e lidos de volta em um mouse real; **a gravação pelo
cabo ainda não foi testada**. O nível de bateria funciona pelo dongle. O mouse devolve o mapa de botões,
mas não o conteúdo das macros, que fica em `~/.config/mousectl/x11-buttons.toml`.
**Macros, os tempos de suspensão e o `reset` ainda não foram testados em um mouse.** Bluetooth não está
implementado. Notas do protocolo: [docs/ATTACKSHARK_X11_PROTOCOL.md](docs/ATTACKSHARK_X11_PROTOCOL.md).

| Área | Suporte |
|---|---|
| **DPI** | Até 8 estágios, 50–22000 DPI (passos de 50 até 10000, 100 até 20000, 200 acima) |
| **Botões** | 6 botões: mouse, teclado, mídia, funções do fabricante e macros |
| **LED** | `off`, `static`, `breathing`, `neon`, `color-breathing`, `static-dpi`, `breathing-dpi`; cor livre, velocidade 1–5, brilho 1–8 (só nos modos fixos). Cor, velocidade e brilho ainda não foram testados em um mouse |
| **Sensor / energia** | Angle snap, ripple control, debounce 4–50 ms, sleep 0,5–30 min, deep sleep 1–60 min |

```bash
mousectl --device x11 info
mousectl --device x11 dpi --stages 800,1600,2400,3200,5000,22000 --default-slot 1
mousectl --device x11 rate 1000
mousectl --device x11 rgb native --mode static --brightness 6
mousectl --device x11 rgb fixed 00ff00
mousectl --device x11 power --sleep 0.5 --deep-sleep 10 --debounce 4
mousectl --device x11 sensor --angle-snap off --ripple on
mousectl --device x11 battery
mousectl --device x11 buttons list
mousectl --device x11 buttons set back key:ctrl+c
mousectl --device x11 buttons set forward 'macro:kd:a;wait:50;ku:a' --repeat while-held
mousectl --device x11 buttons reset
mousectl --device x11 reset --yes
```

## 🏗️ Arquitetura

```text
src/
├── main.rs            CLI (clap) + entrada da GUI, --restore-last / --guard
├── driver/
│   ├── mod.rs         trait MouseDriver, DriverCaps (modelo de capacidades), detect_mice()/open_mouse()
│   ├── logitech_g203.rs   driver HID++ 2.0 (G203 LIGHTSYNC / Prodigy)
│   ├── fantech_vx6.rs     driver do chip "Instant" (Feature report ID 7)
│   ├── attack_shark_x11.rs          driver do Attack Shark X11
│   ├── attack_shark_x11_buttons.rs  mapa de botões e macros do X11
│   └── hidpp/         transporte HID++, tabela de features, layout de perfil 0x8100
├── ui/                art.rs (desenho vetorial por modelo) · led_sim.rs (simuladores de efeito de LED)
├── gui.rs             aplicação egui: abas, seletor de mouse, painéis e estado
├── worker.rs          a única thread que faz I/O HID da GUI
├── cache.rs           último estado lido de cada mouse
├── profiles.rs        biblioteca local de perfis (~/.config/mousectl/profiles.toml)
├── restore.rs         lógica de --restore-last / --guard
├── hwlock.rs          trava de hardware entre processos
└── error.rs
```

- **`trait MouseDriver`** é a única coisa com que a CLI e a GUI conversam: info, DPI, polling, botões, iluminação, mais `dump_memory()` / `restore_memory()` opcionais (VX6).
- **`DriverCaps`** declara o que cada mouse sabe fazer (nº/passo dos estágios de DPI, nº de botões, 3 zonas, cor RGB livre, iluminação idle, G-Shift, modos nativos de LED, faixas de velocidade/brilho). A GUI e a validação da CLI são guiadas por ele: o que o mouse não tem fica oculto em vez de falhar.
- **Regras de segurança mantidas em todos os drivers:** trava de hardware entre processos (`hwlock`), `--guard` apenas para o overlay de 3 Zonas da Logitech e, no VX6, leitura dupla + backup automático antes de cada gravação, conferência por read-back e rollback em caso de divergência.
- Adicionar um mouse: implemente `MouseDriver`, exponha um `CAPS`, registre o VID/PID em `detect_mice()` / `open_mouse()`, acrescente as linhas udev e (opcional) o desenho em `ui/art.rs`.

## 🔁 Como a restauração funciona (udev + guard)

```text
plugar USB ─► udev "add" na interface HID++ (bInterfaceNumber 01) ─► systemd-run
            └► mousectl --restore-last --guard
                 1. tenta a cada 100 ms (até 20 s) até o firmware responder HID++
                 2. Flash já igual ao last_profile.toml? → caminho rápido: sem gravar EEPROM, sem recarregar perfil
                 3. perfil 3 Zonas? → SW control 0x03 + quadro 0x8081
                 4. --guard: fica vivo; a cada 1 s lê a flag de SW control do 0x8071
                             · caiu (resume, reset do MCU, recarga de perfil) → reaplica as zonas
                             · a cada 10 s → reenvia o mesmo quadro como keep-alive
                             · modo Host (prévia ao vivo da GUI) → não interfere
                             · encerra ~30 s após o mouse sumir; um novo plug assume o lugar
```

- **Comportamento de boot.** No firmware `U173.02_B0008` o mouse pode demorar após uma conexão a frio (na unidade de referência foram relatados até ~10–15 s) até o estado de iluminação se assentar e ele responder HID++ de forma confiável.
  Por isso o `mousectl` nunca usa `sleep` fixo: tenta a cada 100 ms com timeouts curtos (600 ms) por requisição, e a restauração em si leva ≈ 0,2 s depois que a interface responde.
- Os **modos nativos** não precisam de nada após o boot — o mouse os executa da EEPROM; o guard fica ocioso (sem tráfego HID) nesses casos.
- Um lock entre processos (`/tmp/mousectl-hw.lock`) impede o guard de se intercalar com uma gravação da GUI/CLI, e cada processo usa seu próprio software ID HID++, então dois clientes no mesmo `hidraw` nunca consomem as respostas um do outro.

## 🩺 Solução de problemas

**Levando para outro PC Linux:** clone o repositório lá e rode `./install.sh` — quem libera o acesso a
`/dev/hidraw*` é a regra udev, então copiar só o binário não basta (se copiou, instale a regra com
`mousectl udev-rules | sudo tee /etc/udev/rules.d/70-mousectl.rules` e depois
`sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw`). Quando o acesso
é negado, o CLI e a GUI avisam. Os perfis ficam em `$XDG_CONFIG_HOME/mousectl` (padrão
`~/.config/mousectl`); copie essa pasta para levá-los junto.

| Sintoma | Verifique |
|---|---|
| `No supported mouse found` / permissão negada | Regra instalada? `ls -l /dev/hidraw*` deve mostrar `crw-rw-rw-`; reconecte após instalar |
| As cores não voltam ao reconectar | `journalctl -b \| grep mousectl`; confirme que `/usr/local/bin/mousectl` existe e que a regra instalada é igual a `data/70-mousectl.rules` |
| As cores mudam sozinhas | Só é possível nas 3 Zonas (overlay na RAM). Veja se o `--guard` está rodando: `pgrep -a mousectl`; confirme que o `power/control` USB do mouse está `on` |
| A regra nunca dispara | **Não** combine `ATTRS{idVendor}` com `ATTRS{bInterfaceNumber}` numa mesma regra udev: todas as chaves de pai precisam casar com o *mesmo* dispositivo pai. A regra distribuída seleciona a interface com `DEVPATH` por esse motivo |

Útil: `udevadm test $(udevadm info -q path -n /dev/hidraw1) add` mostra quais regras/chaves `RUN` casam.

## 🗺️ Roadmap

- [x] Driver do Fantech Phantom II VX6 (`30fa:1040`)
- [x] Driver do Attack Shark X11 (cabo + 2.4 GHz, experimental)
- [ ] Attack Shark X11: verificar gravação pelo cabo e macros no hardware; Bluetooth
- [ ] Mais dispositivos via trait `MouseDriver`
- [ ] Outros mouses Logitech HID++ 2.0 (validar G102 / G203 Prodigy, depois mais)
- [ ] Subcomando CLI `profile` (listar / aplicar / importar / exportar)
- [ ] GUI em inglês (i18n)
- [ ] Empacotamento: AUR, `.deb`/`.rpm`, Flatpak
- [ ] Serviço `systemd` de usuário opcional no lugar da unidade transitória do `systemd-run`

Adicionar um dispositivo: veja [Arquitetura](#-arquitetura).

## ⚠️ Aviso legal & Licença

O `mousectl` grava na flash e na EEPROM do seu mouse. É fornecido **como está, sem garantia**, e **não é afiliado, endossado nem patrocinado pela Logitech** (ou qualquer outro fabricante);
todas as marcas pertencem aos seus donos. Os detalhes do protocolo foram levantados para fins de interoperabilidade; **nenhum software ou binário de fabricante está incluído neste repositório**.

Distribuído sob a [Licença MIT](LICENSE).
