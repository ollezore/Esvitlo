#!/usr/bin/env bash
# Світло — збірка для Linux однією командою:   ./build-linux.sh
# Результат: ./Svitlo-x86_64.AppImage  (+ просто бінарник target/release/svitlo)
set -euo pipefail
cd "$(dirname "$0")"
say() { printf '\n\033[1;33m==> %s\033[0m\n' "$*"; }

say "Системні залежності (потрібен sudo)"
# по одному пакету: якщо якогось немає в репозиторії — пропускаємо; варіанти імені через "|"
install_list() {
  local inst="$1"; shift
  local spec p ok
  for spec in "$@"; do
    ok=0
    IFS='|' read -ra alts <<< "$spec"
    for p in "${alts[@]}"; do
      if $inst "$p" >/dev/null 2>&1; then ok=1; break; fi
    done
    [ $ok = 1 ] || echo "  (пропущено: $spec)"
  done
}
if command -v apt-get >/dev/null; then
  sudo apt-get update || true
  install_list "sudo apt-get install -y" build-essential pkg-config curl wget file git clang python3 \
    "libfontconfig-dev|libfontconfig1-dev" libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libx11-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcursor-dev libxrandr-dev libxi-dev \
    libgl1-mesa-dev libegl1-mesa-dev "libfuse2|libfuse2t64" xdg-utils fonts-noto-core
elif command -v pacman >/dev/null; then
  sudo pacman -Sy --noconfirm || true
  install_list "sudo pacman -S --needed --noconfirm" base-devel pkgconf git curl wget file clang python \
    fontconfig freetype2 libxkbcommon libxkbcommon-x11 wayland libx11 libxcb libxcursor libxrandr libxi mesa libglvnd \
    fuse2 xdg-utils noto-fonts
elif command -v dnf >/dev/null; then
  install_list "sudo dnf install -y" gcc gcc-c++ make git pkgconf-pkg-config curl wget file clang python3 \
    fontconfig-devel freetype-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel libxcb-devel \
    libXcursor-devel libXrandr-devel libXi-devel mesa-libGL-devel mesa-libEGL-devel fuse-libs xdg-utils google-noto-sans-fonts
elif command -v zypper >/dev/null; then
  install_list "sudo zypper --non-interactive install" gcc gcc-c++ make git pkg-config curl wget file clang python3 \
    fontconfig-devel freetype-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel libxcb-devel \
    libXcursor-devel libXrandr-devel libXi-devel Mesa-libGL-devel Mesa-libEGL-devel fuse xdg-utils noto-sans-fonts
else
  echo "Невідомий дистрибутив: поставте вручну gcc, pkg-config, curl, fontconfig-dev, xkbcommon(+x11), wayland, X11/xcb, fuse2"
fi

if ! command -v cargo >/dev/null; then
  say "Ставлю Rust (rustup)"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
fi
source "$HOME/.cargo/env" 2>/dev/null || true

say "Збираю (перший раз 5–15 хвилин)"
cargo build --release

say "Збираю AppDir"
rm -rf AppDir && mkdir -p AppDir/usr/bin
cp target/release/svitlo AppDir/usr/bin/svitlo
cp packaging/svitlo.svg AppDir/svitlo.svg
cat > AppDir/svitlo.desktop <<D
[Desktop Entry]
Type=Application
Name=Світло
Comment=Графік відключень світла
Exec=svitlo
Icon=svitlo
Categories=Utility;
Terminal=false
D
cat > AppDir/AppRun <<'A'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/usr/bin/svitlo" "$@"
A
chmod +x AppDir/AppRun

say "Завантажую appimagetool"
[ -x appimagetool ] || { wget -q -O appimagetool https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage; chmod +x appimagetool; }

say "Пакую AppImage"
ARCH=x86_64 ./appimagetool --appimage-extract-and-run AppDir Svitlo-x86_64.AppImage
chmod +x Svitlo-x86_64.AppImage
say "Готово: $(pwd)/Svitlo-x86_64.AppImage   — запуск: ./Svitlo-x86_64.AppImage"
