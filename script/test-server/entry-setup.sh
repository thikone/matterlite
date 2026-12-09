#!/usr/bin/env bash
# Runs the official Mattermost Enterprise Edition image in Docker on the Ubuntu VM, next to the
# source-built Team Edition server. Without a license key the Enterprise build applies a free
# "Mattermost Entry" license (all Enterprise Advanced features except compliance, delegated admin
# roles and high availability; 10,000-message history limit; no expiry). Idempotent.
#
#   ssh andrew@ubuntu 'bash -s' < script/test-server/entry-setup.sh
#   ssh andrew@ubuntu 'TARGET=entry bash -s' < script/test-server/seed.sh
#
# RESET=1 deletes the containers and all their volumes (database, files, config, plugins) first,
# so the server starts fresh; seed it again afterwards. Needs setup.sh to have run first (the
# test CA, the server certificate and nginx come from there).
set -euo pipefail

MM_IMAGE="${MM_IMAGE:-mattermost/mattermost-enterprise-edition:12.2.0}"
# http on 8066 for direct access, https/wss on 8443 through nginx (the Team server uses 8065/443).
HTTP_PORT=8066
HTTPS_PORT=8443
SITE_URL="${SITE_URL:-http://ubuntu:$HTTP_PORT}"
RESET="${RESET:-0}"

DIR="$HOME/mm-entry"          # compose project
OUT_DIR="$HOME/mm-entry-server" # seed.sh output (credentials.env)
CONTAINER=mm-entry
DOCKER="sudo docker"

step() { printf '\n==> %s\n' "$*"; }

[[ -f /etc/ssl/matterlite/server.crt ]] || { echo "Run setup.sh first (test CA, certificate, nginx)" >&2; exit 1; }

step "Docker"
if ! command -v docker >/dev/null || ! docker compose version >/dev/null 2>&1; then
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q docker.io docker-compose-v2 >/dev/null
fi
sudo systemctl enable -q --now docker
$DOCKER --version

step "Compose project in $DIR ($MM_IMAGE)"
mkdir -p "$DIR"
# Postgres listens only on the compose network. Settings that come from the environment are
# read-only in the System Console, so only the database and local mode are set here; the rest
# is patched into the config below and stays editable.
cat > "$DIR/docker-compose.yml" <<EOF
name: mm-entry
services:
  postgres:
    image: postgres:18-alpine
    restart: unless-stopped
    environment:
      POSTGRES_USER: mmuser
      POSTGRES_PASSWORD: mostest_password
      POSTGRES_DB: mattermost
    volumes:
      - db:/var/lib/postgresql
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U mmuser -d mattermost"]
      interval: 5s
      retries: 30

  mattermost:
    image: $MM_IMAGE
    container_name: $CONTAINER
    restart: unless-stopped
    depends_on:
      postgres:
        condition: service_healthy
    environment:
      TZ: UTC
      MM_SQLSETTINGS_DRIVERNAME: postgres
      MM_SQLSETTINGS_DATASOURCE: postgres://mmuser:mostest_password@postgres:5432/mattermost?sslmode=disable&connect_timeout=10
      MM_SERVICESETTINGS_ENABLELOCALMODE: "true"
    ports:
      - "$HTTP_PORT:8065"
    volumes:
      - config:/mattermost/config
      - data:/mattermost/data
      - logs:/mattermost/logs
      - plugins:/mattermost/plugins
      - client-plugins:/mattermost/client/plugins
      - bleve:/mattermost/bleve-indexes

volumes:
  db:
  config:
  data:
  logs:
  plugins:
  client-plugins:
  bleve:
EOF

if [[ "$RESET" == 1 ]]; then
  step "Reset: removing the containers and volumes"
  $DOCKER compose -f "$DIR/docker-compose.yml" down -v --remove-orphans </dev/null
  rm -rf "$OUT_DIR"
fi

step "Starting"
$DOCKER compose -f "$DIR/docker-compose.yml" up -d --quiet-pull </dev/null
for _ in $(seq 150); do
  curl -fsS "http://localhost:$HTTP_PORT/api/v4/system/ping" >/dev/null 2>&1 && break
  sleep 2
done
curl -fsS "http://localhost:$HTTP_PORT/api/v4/system/ping"; echo

step "Server configuration"
# The same settings setup.sh patches into the Team server, apart from the URLs. The image has
# no shell, so the patch file goes in with `docker cp`.
PATCH=$(mktemp)
cat > "$PATCH" <<EOF
{
  "ServiceSettings": {
    "SiteURL": "$SITE_URL",
    "ListenAddress": ":8065",
    "EnableUserAccessTokens": true,
    "EnableBotAccountCreation": true,
    "EnableMultifactorAuthentication": true,
    "EnableCustomEmoji": true,
    "EnableIncomingWebhooks": true,
    "EnableOutgoingWebhooks": true,
    "EnableCommands": true,
    "EnablePostUsernameOverride": true,
    "EnablePostIconOverride": true,
    "EnableLinkPreviews": true,
    "EnableLatex": true,
    "EnableInlineLatex": true,
    "TrustedProxyIPHeader": ["X-Forwarded-For", "X-Real-IP"]
  },
  "TeamSettings": {
    "EnableOpenServer": true,
    "MaxUsersPerTeam": 1000
  },
  "EmailSettings": {
    "SendEmailNotifications": false,
    "RequireEmailVerification": false,
    "EnablePreviewModeBanner": false
  },
  "PluginSettings": {
    "Enable": true,
    "EnableUploads": true,
    "RequirePluginSignature": false,
    "EnableMarketplace": false
  },
  "RateLimitSettings": { "Enable": false },
  "LogSettings": { "ConsoleLevel": "INFO", "FileLevel": "INFO" }
}
EOF
chmod 644 "$PATCH"
$DOCKER cp -q "$PATCH" "$CONTAINER:/tmp/config-patch.json"
rm "$PATCH"
$DOCKER exec "$CONTAINER" mmctl --local config patch /tmp/config-patch.json </dev/null >/dev/null
$DOCKER exec "$CONTAINER" mmctl --local config get ServiceSettings.SiteURL </dev/null
$DOCKER exec "$CONTAINER" mattermost version </dev/null 2>/dev/null | grep -E '^(Version|Build Enterprise Ready)' || true
# The Entry license is applied in memory at startup; the client license shows it.
curl -fsS "http://localhost:$HTTP_PORT/api/v4/license/client?format=old" \
  | jq -r '"License: IsLicensed=\(.IsLicensed) SkuShortName=\(.SkuShortName // "-")"'

step "HTTPS/WSS: nginx on :$HTTPS_PORT"
# Same certificate as https://ubuntu (it names the host, not the port), so clients that trust
# the test CA need nothing more.
sudo tee /etc/nginx/sites-available/mattermost-entry >/dev/null <<EOF
upstream mattermost_entry {
    server 127.0.0.1:$HTTP_PORT;
    keepalive 32;
}

server {
    listen $HTTPS_PORT ssl;
    listen [::]:$HTTPS_PORT ssl;
    http2 on;
    server_name ubuntu andrew-ubuntu localhost;

    ssl_certificate     /etc/ssl/matterlite/server.crt;
    ssl_certificate_key /etc/ssl/matterlite/server.key;
    ssl_protocols TLSv1.2 TLSv1.3;

    client_max_body_size 110M;

    location ~ /api/v[0-9]+/(users/)?websocket\$ {
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host \$http_host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header X-Frame-Options SAMEORIGIN;
        proxy_buffers 256 16k;
        proxy_buffer_size 16k;
        client_body_timeout 60s;
        send_timeout 300s;
        lingering_timeout 5s;
        proxy_connect_timeout 90s;
        proxy_send_timeout 300s;
        proxy_read_timeout 90s;
        proxy_http_version 1.1;
        proxy_pass http://mattermost_entry;
    }

    location / {
        proxy_set_header Connection "";
        proxy_set_header Host \$http_host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header X-Frame-Options SAMEORIGIN;
        proxy_buffers 256 16k;
        proxy_buffer_size 16k;
        proxy_read_timeout 600s;
        proxy_http_version 1.1;
        proxy_pass http://mattermost_entry;
    }
}
EOF
sudo ln -sf /etc/nginx/sites-available/mattermost-entry /etc/nginx/sites-enabled/mattermost-entry
sudo nginx -t -q
sudo systemctl reload-or-restart nginx
# A reload binds the new port asynchronously.
for _ in $(seq 10); do
  curl -fsS "https://localhost:$HTTPS_PORT/api/v4/system/ping" >/dev/null 2>&1 && break
  sleep 1
done
curl -fsS "https://localhost:$HTTPS_PORT/api/v4/system/ping" >/dev/null
echo "https://localhost:$HTTPS_PORT OK"

step "Done: $SITE_URL and https://ubuntu:$HTTPS_PORT (logs: sudo docker logs -f $CONTAINER). Seed: TARGET=entry seed.sh"
