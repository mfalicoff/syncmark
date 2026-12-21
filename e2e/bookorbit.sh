#!/usr/bin/env bash
# Run a throwaway BookOrbit (plus pgvector Postgres) under podman/docker and set it up for
# SyncMark end-to-end tests: admin account, a library holding the generated test EPUB, and a
# KOReader sync user.
#
#   e2e/bookorbit.sh up     # start + set up; writes e2e/.state/env
#   e2e/bookorbit.sh down   # remove containers, network and state
#
# Then: source e2e/.state/env and run the tests (see e2e/README.md). Run it inside
# `nix develop .#e2e` (it needs zip and python3).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
state=${E2E_STATE:-$here/.state}
image=${BOOKORBIT_IMAGE:-ghcr.io/bookorbit/bookorbit:3.13.0}
pg_image=${PG_IMAGE:-docker.io/pgvector/pgvector:pg18-trixie}
port=${BOOKORBIT_PORT:-3399}
engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker)}
net=syncmark-e2e
db=syncmark-e2e-db
app=syncmark-e2e-app
url=http://127.0.0.1:$port
api=$url/api/v1

admin_user=admin
admin_pass=SyncMark-e2e-1
kosync_user=syncmark
kosync_pass=syncmark-e2e-pass
bootstrap=syncmark-e2e-bootstrap-token

log() { printf '[e2e] %s\n' "$*" >&2; }

wait_for() { # wait_for DESCRIPTION SECONDS COMMAND...
  local what=$1 secs=$2; shift 2
  for _ in $(seq "$secs"); do "$@" >/dev/null 2>&1 && return 0; sleep 1; done
  log "timed out waiting for $what"; return 1
}

json() { # json METHOD PATH [BODY] [extra curl args...]
  local method=$1 path=$2 body=${3:-}; shift 3 || shift $#
  curl -sS --fail-with-body -X "$method" "$api$path" -H 'content-type: application/json' \
    ${body:+--data "$body"} "$@"
}

down() {
  "$engine" rm -f "$app" "$db" >/dev/null 2>&1 || true
  "$engine" network rm "$net" >/dev/null 2>&1 || true
  rm -rf "$state"
  log "removed"
}

up() {
  down
  mkdir -p "$state/books"
  "$here/make_epub.sh" "$state/books/syncmark-test.epub"
  "$here/make_epub.sh" "$state/books/syncmark-lopsided.epub" lopsided
  "$here/make_epub.sh" "$state/books/syncmark-long.epub" long

  "$engine" network create "$net" >/dev/null
  log "starting postgres"
  "$engine" run -d --name "$db" --network "$net" \
    -e POSTGRES_USER=bookorbit -e POSTGRES_PASSWORD=bookorbit -e POSTGRES_DB=bookorbit \
    "$pg_image" >/dev/null
  # Over TCP: during first-time init the image runs a temporary socket-only server.
  wait_for postgres 60 "$engine" exec "$db" pg_isready -h 127.0.0.1 -U bookorbit -d bookorbit

  log "starting $image on $url"
  "$engine" run -d --name "$app" --network "$net" -p "127.0.0.1:$port:3000" \
    -e NODE_ENV=production -e PORT=3000 \
    -e POSTGRES_HOST="$db" -e POSTGRES_PORT=5432 \
    -e POSTGRES_USER=bookorbit -e POSTGRES_PASSWORD=bookorbit -e POSTGRES_DB=bookorbit \
    -e JWT_SECRET=syncmark-e2e-jwt-secret-0123456789abcdef \
    -e SETUP_BOOTSTRAP_TOKEN="$bootstrap" \
    -e APP_URL="$url" -e CLIENT_URL="$url" -e TZ=UTC \
    -e LIBRARY_BROWSE_ROOT=/books \
    -v "$state/books:/books:ro,Z" \
    "$image" >/dev/null
  wait_for "BookOrbit API" 180 curl -sf "$api/auth/setup-status"

  log "creating admin"
  json POST /auth/setup "{\"username\":\"$admin_user\",\"name\":\"Admin\",\"email\":\"admin@example.test\",\"password\":\"$admin_pass\"}" \
    -H "x-setup-token: $bootstrap" >/dev/null
  token=$(json POST /auth/login "{\"username\":\"$admin_user\",\"password\":\"$admin_pass\"}" | sed -n 's/.*"accessToken":"\([^"]*\)".*/\1/p')
  [ -n "$token" ] || { log "login failed"; exit 1; }
  auth=(-H "authorization: Bearer $token")

  log "creating library on /books"
  json POST /libraries '{"name":"SyncMark e2e","icon":"book","folders":["/books"],"readOnly":true}' "${auth[@]}" >/dev/null

  log "creating KOReader sync user"
  json POST /koreader/credentials "{\"username\":\"$kosync_user\",\"password\":\"$kosync_pass\"}" "${auth[@]}" >/dev/null
  key=$(printf %s "$kosync_pass" | { md5sum 2>/dev/null || md5 -q; } | cut -d' ' -f1)

  log "waiting for the scan to pick up the test books"
  manifest() {
    curl -sf "$api/koreader/plugin/catalog/manifest?size=50" -H 'accept: application/vnd.koreader.v1+json' \
      -H "x-auth-user: $kosync_user" -H "x-auth-key: $key"
  }
  # Prints shell exports for the book titled $1 under the variable prefix $2 (needs python3).
  book_env() {
    manifest | python3 -c '
import json, sys
title, prefix = sys.argv[1], sys.argv[2]
for book in json.load(sys.stdin)["items"]:
    if book["title"] == title:
        f = next(f for f in book["files"] if f["format"] == "epub" and f.get("fileHash"))
        values = {"HASH": f["fileHash"], "BOOK_ID": book["id"], "FILE_ID": f["id"], "DOWNLOAD": f["downloadUrl"]}
        for key, value in values.items():
            print(f"export {prefix}_{key}={value}")
        sys.exit(0)
sys.exit(1)' "$1" "$2"
  }
  has_books() {
    book_env "SyncMark Test Book" BOOK >/dev/null && book_env "SyncMark Lopsided Edition" LOPSIDED >/dev/null &&
      book_env "SyncMark Long Chapters" LONG >/dev/null
  }
  wait_for "test books in catalog" 120 has_books

  {
    echo "export BOOKORBIT_URL=$url"
    echo "export BOOKORBIT_ADMIN_USER=$admin_user"
    echo "export BOOKORBIT_ADMIN_PASSWORD=$admin_pass"
    echo "export KOSYNC_USER=$kosync_user"
    echo "export KOSYNC_PASSWORD=$kosync_pass"
    echo "export BOOK_FILE=$state/books/syncmark-test.epub"
    book_env "SyncMark Test Book" BOOK
    book_env "SyncMark Lopsided Edition" LOPSIDED
    book_env "SyncMark Long Chapters" LONG
  } > "$state/env"
  log "ready: $url (admin $admin_user / $admin_pass)"
  log "source $state/env"
}

case ${1:-} in
  up) up ;;
  down) down ;;
  *) echo "usage: $0 up|down" >&2; exit 2 ;;
esac
