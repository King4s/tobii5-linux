#!/usr/bin/env bash
set -euo pipefail

# One-command installer for tobii5-linux (Part 1: tobii5d + wizard, Part 2: ETS2/ATS shims).

REPO="King4s/tobii5-linux"
RELEASE_BASE="https://github.com/${REPO}/releases/latest/download"
FROM_DIR=""
INSTALL_PROTON=0
INSTALL_SYSTEMD=0
SKIP_LIBLINUXTRACK=0

usage() {
  cat <<EOF
Usage: install.sh [options]

Options:
  --from-dir <dir>        Install assets from a local directory instead of downloading
  --proton                Auto-detect Steam/Flatpak ETS2 & ATS and install tobii_gameintegration_x64.dll (with .orig backup)
  --systemd               Install and enable the tobii5d systemd user service
  --skip-liblinuxtrack    Skip installing /usr/local/lib/liblinuxtrack.so.0
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --from-dir)
      FROM_DIR="${2:-}"
      shift 2
      ;;
    --proton)
      INSTALL_PROTON=1
      shift
      ;;
    --systemd)
      INSTALL_SYSTEMD=1
      shift
      ;;
    --skip-liblinuxtrack)
      SKIP_LIBLINUXTRACK=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

TMP_DIR=""
cleanup() {
  if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
    rm -rf "${TMP_DIR}"
  fi
}
trap cleanup EXIT

if [[ -n "${FROM_DIR}" ]]; then
  SRC_DIR="${FROM_DIR}"
else
  TMP_DIR="$(mktemp -d)"
  SRC_DIR="${TMP_DIR}"
  echo "==> Downloading latest release assets from ${REPO}..."
  for f in tobii5d tobii5-calibrate.py 99-tobii-eyetracker5.rules tobii5d.service liblinuxtrack.so.0 tobii_gameintegration_x64.dll SHA256SUMS.txt; do
    curl -fsSL -o "${SRC_DIR}/${f}" "${RELEASE_BASE}/${f}"
  done
  echo "==> Verifying SHA256SUMS.txt..."
  (
    cd "${SRC_DIR}"
    grep -E ' (tobii5d|tobii5-calibrate\.py|99-tobii-eyetracker5\.rules|tobii5d\.service|liblinuxtrack\.so\.0|tobii_gameintegration_x64\.dll)$' SHA256SUMS.txt | sha256sum -c -
  )
fi

echo "==> Installing udev rule (sudo)..."
sudo install -Dm644 "${SRC_DIR}/99-tobii-eyetracker5.rules" /etc/udev/rules.d/99-tobii-eyetracker5.rules
sudo udevadm control --reload-rules
sudo udevadm trigger

echo "==> Installing tobii5d and tobii5-calibrate.py to ~/.local/bin/..."
install -Dm755 "${SRC_DIR}/tobii5d" "${HOME}/.local/bin/tobii5d"
install -Dm755 "${SRC_DIR}/tobii5-calibrate.py" "${HOME}/.local/bin/tobii5-calibrate.py"

if [[ "${SKIP_LIBLINUXTRACK}" -eq 0 ]]; then
  echo "==> Installing liblinuxtrack.so.0 to /usr/local/lib/ (sudo)..."
  sudo install -Dm755 "${SRC_DIR}/liblinuxtrack.so.0" /usr/local/lib/liblinuxtrack.so.0
  sudo ln -sf /usr/local/lib/liblinuxtrack.so.0 /usr/local/lib/liblinuxtrack.so
  sudo ldconfig
fi

if [[ "${INSTALL_SYSTEMD}" -eq 1 ]]; then
  echo "==> Installing and enabling tobii5d systemd user service..."
  install -Dm644 "${SRC_DIR}/tobii5d.service" "${HOME}/.config/systemd/user/tobii5d.service"
  systemctl --user daemon-reload
  systemctl --user enable --now tobii5d.service
fi

if [[ "${INSTALL_PROTON}" -eq 1 ]]; then
  echo "==> Searching for ETS2 / ATS Proton installations..."
  STEAM_ROOTS=(
    "${HOME}/.steam/steam"
    "${HOME}/.local/share/Steam"
    "${HOME}/.var/app/com.valvesoftware.Steam/.local/share/Steam"
  )
  FOUND=0
  for root in "${STEAM_ROOTS[@]}"; do
    for game in "Euro Truck Simulator 2" "American Truck Simulator"; do
      bin_dir="${root}/steamapps/common/${game}/bin/win_x64"
      if [[ -d "${bin_dir}" && -f "${bin_dir}/tobii_gameintegration_x64.dll" ]]; then
        if [[ ! -f "${bin_dir}/tobii_gameintegration_x64.dll.orig" ]]; then
          cp "${bin_dir}/tobii_gameintegration_x64.dll" "${bin_dir}/tobii_gameintegration_x64.dll.orig"
          echo "    Backed up original DLL for ${game}"
        fi
        cp "${SRC_DIR}/tobii_gameintegration_x64.dll" "${bin_dir}/tobii_gameintegration_x64.dll"
        echo "    Installed shim into ${bin_dir}"
        FOUND=1
      fi
    done
  done
  if [[ "${FOUND}" -eq 0 ]]; then
    echo "    No standard ETS2/ATS Proton directory found (copy tobii_gameintegration_x64.dll manually if using a custom library)."
  fi
fi

echo "==> Done! Run 'tobii5d probe' and 'tobii5-calibrate.py' to get started."
