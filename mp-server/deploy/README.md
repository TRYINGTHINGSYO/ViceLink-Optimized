# 24/7 Dedicated Server on Linux

Runs `vicelink-server` around the clock and lists it in the in-game **Server Browser** through the live list service (`https://vicelink.vicelink-mp.workers.dev`).

The full guide (Windows too, security, updates, backups) is [docs/HOSTING.md](../../docs/HOSTING.md) ([Arabic](../../docs/HOSTING.ar.md)).

| File | What it is |
| --- | --- |
| `setup-vps.sh` | Run once as root on a fresh Debian/Ubuntu VPS: admin user, SSH keys only, firewall, security updates, Docker, `/opt/vicelink` |
| `deploy.sh <tag> ["reason"]` | Build a tag, 60 s countdown for players, clean stop, backup, swap, start, health check, automatic rollback |
| `Dockerfile`, `docker-compose.yml`, `.env.example` | The container (host networking, `restart: unless-stopped`, data in `DATA_DIR`) |
| `vicelink-server.service` | systemd unit, the alternative to Docker |

## Quick start (after `setup-vps.sh`)

```bash
sudo nano /opt/vicelink/src/mp-server/deploy/.env     # PUBLIC_ADDRESS=<public IP>:27460, SERVER_NAME
sudo /opt/vicelink/src/mp-server/deploy/deploy.sh <tag>
```

## Day to day

| What | Command |
| --- | --- |
| Logs | `docker logs -f vicelink-mp`, or files in `/opt/vicelink/data/logs/` |
| Console | `docker attach vicelink-mp`, detach with **Ctrl+P, Ctrl+Q** (Ctrl+C stops the server) |
| One command without attaching | `echo "say Back in 5 minutes" \| sudo tee /opt/vicelink/data/console.cmd` |
| Update | `sudo /opt/vicelink/src/mp-server/deploy/deploy.sh <tag> "reason"` |
| Stop / start | `cd /opt/vicelink/src/mp-server/deploy && sudo docker compose stop` / `sudo docker compose up -d` |
