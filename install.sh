#!/usr/bin/env bash
# mousectl quick installer / instalador rápido
#
#   ./install.sh                # build (release) + install binary, udev rule, desktop entry, icon
#   ./install.sh --no-build     # reuse an existing target/release/mousectl
#   ./install.sh --uninstall    # remove everything this script installed
#
# Run it as your normal user: `sudo` is invoked only for the system files
# (/usr/local/bin and /etc/udev/rules.d). / Rode como usuário normal: o `sudo` é usado só
# para os arquivos de sistema.
#
# Env: PREFIX (default /usr/local), DESTDIR (staging root; skips sudo and udev reload).

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
DESTDIR="${DESTDIR:-}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

BIN_DIR="${DESTDIR}${PREFIX}/bin"
UDEV_DIR="${DESTDIR}/etc/udev/rules.d"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS_DIR="${DESTDIR}${DATA_HOME}/applications"
ICON_DIR="${DESTDIR}${DATA_HOME}/icons/hicolor/scalable/apps"

DO_BUILD=1 DO_UDEV=1 DO_DESKTOP=1 UNINSTALL=0
for arg in "$@"; do
  case "$arg" in
    --no-build)   DO_BUILD=0 ;;
    --no-udev)    DO_UDEV=0 ;;
    --no-desktop) DO_DESKTOP=0 ;;
    --uninstall)  UNINSTALL=1 ;;
    -h|--help)    sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg (see --help)" >&2; exit 2 ;;
  esac
done

if [[ $EUID -eq 0 && -z "$DESTDIR" ]]; then
  echo "Do not run as root; run as your user (sudo is called when needed)." >&2
  echo "Não rode como root; rode como seu usuário (o sudo é chamado quando necessário)." >&2
  exit 1
fi

# Use sudo only for real system installs.
if [[ -n "$DESTDIR" ]]; then SUDO=""; else SUDO="sudo"; fi
say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }

if [[ $UNINSTALL -eq 1 ]]; then
  say "Removing mousectl"
  $SUDO rm -f "$BIN_DIR/mousectl" "$UDEV_DIR/70-mousectl.rules" "$UDEV_DIR/99-mousectl.rules"
  rm -f "$APPS_DIR/mousectl.desktop" "$ICON_DIR/mousectl.svg"
  if [[ -z "$DESTDIR" ]]; then
    $SUDO udevadm control --reload-rules
  fi
  echo "A running restore guard exits by itself ~30 s after the mouse is unplugged."
  echo "Done. Your profiles in ~/.config/mousectl were kept. / Seus perfis em ~/.config/mousectl foram mantidos."
  exit 0
fi

if [[ $DO_BUILD -eq 1 ]]; then
  command -v cargo >/dev/null || { echo "cargo not found: install Rust (https://rustup.rs) / instale o Rust." >&2; exit 1; }
  say "Building (cargo build --release)"
  # Keep the builder's home directory out of the installed binary (panic messages embed paths).
  (cd "$ROOT" && RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~" cargo build --release)
fi
[[ -x "$ROOT/target/release/mousectl" ]] || { echo "target/release/mousectl not found; run without --no-build." >&2; exit 1; }

say "Installing binary -> $BIN_DIR/mousectl"
$SUDO install -Dm755 "$ROOT/target/release/mousectl" "$BIN_DIR/mousectl"

if [[ $DO_UDEV -eq 1 ]]; then
  say "Installing udev rule -> $UDEV_DIR/70-mousectl.rules"
  $SUDO install -Dm644 "$ROOT/data/70-mousectl.rules" "$UDEV_DIR/70-mousectl.rules"
  # The restore rule runs the binary by absolute path: follow a custom PREFIX.
  $SUDO sed -i "s|/usr/local/bin/mousectl|${PREFIX}/bin/mousectl|g" "$UDEV_DIR/70-mousectl.rules"
  $SUDO rm -f "$UDEV_DIR/99-mousectl.rules"  # old name: too late for TAG+="uaccess"
  if [[ -z "$DESTDIR" ]]; then
    $SUDO udevadm control --reload-rules
    # 'change' refreshes permissions of the already-plugged mouse without re-running the restore rule.
    $SUDO udevadm trigger --subsystem-match=usb --subsystem-match=hidraw --action=change
    $SUDO udevadm settle --timeout=10 || true
  fi
fi

if [[ $DO_DESKTOP -eq 1 ]]; then
  say "Installing desktop entry and icon (user scope)"
  install -Dm644 "$ROOT/data/mousectl.desktop" "$APPS_DIR/mousectl.desktop"
  install -Dm644 "$ROOT/data/mousectl.svg" "$ICON_DIR/mousectl.svg"
  if [[ -z "$DESTDIR" ]]; then
    command -v update-desktop-database >/dev/null && update-desktop-database "$APPS_DIR" 2>/dev/null || true
  fi
fi

cat <<MSG

Installed. / Instalado.
  GUI:  mousectl            (or the "mousectl" launcher / ou o atalho "mousectl")
  CLI:  mousectl --help
Unplug and replug the mouse once so the udev restore rule runs on the next plug-in.
Desconecte e reconecte o mouse uma vez para a regra de restauração rodar no próximo plug.
MSG
