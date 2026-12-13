#!/usr/bin/env bash
# Prepares a fresh Debian or Ubuntu VPS for the Vice Link dedicated server. Run once as root:
#
#   sudo bash setup-vps.sh [--user NAME] [--game-port 27460] [--repo URL]
#
# It is safe to run again: every step checks first and says what it did or skipped.
#  1. Installs updates tools, git, curl, ufw, unattended-upgrades and Docker (Docker's own apt repo).
#  2. Creates a non-root admin user (default "deploy") with sudo and docker rights.
#  3. SSH: key-only login, no root login. Only done when the admin user has a working key
#     (copied from root's authorized_keys if needed), so nobody gets locked out.
#  4. Firewall: allows only SSH (the port(s) sshd listens on, tcp) and the game port (udp).
#  5. Automatic security updates.
#  6. Creates /opt/vicelink/{data,deploy-backups}, clones the repository (with --repo) and
#     writes mp-server/deploy/.env from the example if missing.
# No secrets are written by this script.
set -euo pipefail

ADMIN_USER="deploy"
GAME_PORT="27460"
REPO_URL=""
BASE="/opt/vicelink"
DATA_UID="10001"

say() { printf '[setup] %s\n' "$*"; }
die() { printf '[setup] ERROR: %s\n' "$*" >&2; exit 1; }

while [ "$#" -gt 0 ]; do
    case "$1" in
        --user) ADMIN_USER="${2:?--user needs a name}"; shift 2 ;;
        --game-port) GAME_PORT="${2:?--game-port needs a number}"; shift 2 ;;
        --repo) REPO_URL="${2:?--repo needs a URL}"; shift 2 ;;
        -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done

[ "$(id -u)" -eq 0 ] || die "run as root (sudo bash $0)"
[[ "$ADMIN_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "invalid user name: $ADMIN_USER"
[[ "$GAME_PORT" =~ ^[0-9]+$ ]] && [ "$GAME_PORT" -ge 1 ] && [ "$GAME_PORT" -le 65535 ] || die "invalid game port: $GAME_PORT"

# shellcheck disable=SC1091
. /etc/os-release
case "${ID:-}" in
    debian|ubuntu) ;;
    *) die "this script supports Debian and Ubuntu only (found: ${ID:-unknown})" ;;
esac
export DEBIAN_FRONTEND=noninteractive

# 1. Packages ------------------------------------------------------------------------------
say "Installing base packages"
apt-get update -q
apt-get install -y -q ca-certificates curl git ufw unattended-upgrades openssh-server sudo

if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
    say "Docker and the compose plugin are already installed: skipped"
else
    say "Installing Docker from Docker's apt repository"
    install -m 0755 -d /etc/apt/keyrings
    curl -fsSL "https://download.docker.com/linux/${ID}/gpg" -o /etc/apt/keyrings/docker.asc
    chmod a+r /etc/apt/keyrings/docker.asc
    printf 'deb [arch=%s signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/%s %s stable\n' \
        "$(dpkg --print-architecture)" "$ID" "$VERSION_CODENAME" > /etc/apt/sources.list.d/docker.list
    apt-get update -q
    apt-get install -y -q docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    systemctl enable --now docker
fi

# 2. Admin user ----------------------------------------------------------------------------
if id "$ADMIN_USER" >/dev/null 2>&1; then
    say "User $ADMIN_USER exists: skipped creating it"
else
    useradd --create-home --shell /bin/bash "$ADMIN_USER"
    say "Created user $ADMIN_USER (no password: it logs in with an SSH key)"
fi
usermod -aG sudo,docker "$ADMIN_USER"
SUDOERS="/etc/sudoers.d/90-vicelink-$ADMIN_USER"
if [ ! -f "$SUDOERS" ]; then
    # Key-only login means the user has no password to type for sudo.
    printf '%s ALL=(ALL) NOPASSWD:ALL\n' "$ADMIN_USER" > "$SUDOERS.tmp"
    chmod 0440 "$SUDOERS.tmp"
    visudo -cf "$SUDOERS.tmp" >/dev/null || { rm -f "$SUDOERS.tmp"; die "sudoers check failed"; }
    mv "$SUDOERS.tmp" "$SUDOERS"
    say "Gave $ADMIN_USER sudo without a password"
fi

# 3. SSH keys, then key-only login ---------------------------------------------------------
USER_HOME="$(getent passwd "$ADMIN_USER" | cut -d: -f6)"
AUTH_KEYS="$USER_HOME/.ssh/authorized_keys"
if [ ! -s "$AUTH_KEYS" ] && [ -s /root/.ssh/authorized_keys ]; then
    install -d -m 0700 -o "$ADMIN_USER" -g "$ADMIN_USER" "$USER_HOME/.ssh"
    install -m 0600 -o "$ADMIN_USER" -g "$ADMIN_USER" /root/.ssh/authorized_keys "$AUTH_KEYS"
    say "Copied root's SSH keys to $ADMIN_USER"
fi

key_ok=0
if [ -s "$AUTH_KEYS" ] && ssh-keygen -l -f "$AUTH_KEYS" >/dev/null 2>&1; then
    key_ok=1
fi
SSHD_DROPIN="/etc/ssh/sshd_config.d/01-vicelink-hardening.conf"
if [ "$key_ok" -ne 1 ]; then
    say "WARNING: $ADMIN_USER has no valid SSH key in $AUTH_KEYS."
    say "WARNING: password login and root login were LEFT ON so you are not locked out."
    say "WARNING: add your public key there, then run this script again."
elif ! grep -Eq '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' /etc/ssh/sshd_config; then
    say "WARNING: /etc/ssh/sshd_config does not include sshd_config.d: SSH hardening skipped."
else
    printf '%s\n' \
        "# Written by Vice Link setup-vps.sh: SSH keys only, no root login." \
        "PubkeyAuthentication yes" \
        "PasswordAuthentication no" \
        "KbdInteractiveAuthentication no" \
        "PermitRootLogin no" > "$SSHD_DROPIN.tmp"
    mv "$SSHD_DROPIN.tmp" "$SSHD_DROPIN"
    if sshd -t; then
        systemctl reload ssh 2>/dev/null || systemctl reload sshd
        say "SSH: key-only login for $ADMIN_USER, root login and passwords turned off"
        say "Keep this session open and test 'ssh $ADMIN_USER@<this server>' from another window first."
    else
        rm -f "$SSHD_DROPIN"
        die "sshd rejected the new settings; nothing was changed"
    fi
fi

# 4. Firewall ------------------------------------------------------------------------------
# The ports sshd really listens on, so this session can't be cut off.
mapfile -t SSH_PORTS < <(sshd -T 2>/dev/null | awk '$1 == "port" { print $2 }' | sort -u)
[ "${#SSH_PORTS[@]}" -gt 0 ] || SSH_PORTS=(22)
ufw default deny incoming >/dev/null
ufw default allow outgoing >/dev/null
for p in "${SSH_PORTS[@]}"; do
    ufw allow "$p/tcp" >/dev/null
done
ufw allow "$GAME_PORT/udp" >/dev/null
ufw --force enable >/dev/null
say "Firewall: only ${SSH_PORTS[*]}/tcp (SSH) and $GAME_PORT/udp (game) are open"

# 5. Automatic security updates ------------------------------------------------------------
printf '%s\n' 'APT::Periodic::Update-Package-Lists "1";' 'APT::Periodic::Unattended-Upgrade "1";' \
    > /etc/apt/apt.conf.d/20auto-upgrades
systemctl enable --now unattended-upgrades >/dev/null 2>&1 || true
say "Automatic security updates: on"

# 6. Folders and the source ----------------------------------------------------------------
install -d -m 0755 "$BASE"
install -d -m 0750 -o "$DATA_UID" -g "$DATA_UID" "$BASE/data"
install -d -m 0750 "$BASE/deploy-backups"
say "Data folder: $BASE/data (owned by uid $DATA_UID, the server inside the container)"
if [ -d "$BASE/src/.git" ]; then
    say "Source already in $BASE/src: skipped cloning"
elif [ -n "$REPO_URL" ]; then
    git clone --quiet "$REPO_URL" "$BASE/src"
    say "Cloned the repository into $BASE/src"
else
    say "No --repo given: clone the repository into $BASE/src yourself"
fi
ENV_FILE="$BASE/src/mp-server/deploy/.env"
if [ -d "$BASE/src/mp-server/deploy" ] && [ ! -f "$ENV_FILE" ]; then
    install -m 0600 "$BASE/src/mp-server/deploy/.env.example" "$ENV_FILE"
    say "Wrote $ENV_FILE from the example: set PUBLIC_ADDRESS and SERVER_NAME in it (sudo nano)"
fi

say "Done. Next: sudo nano $ENV_FILE, then: sudo $BASE/src/mp-server/deploy/deploy.sh <tag>"
