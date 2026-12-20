#!/bin/sh
set -eu

# Layer 2 POSIX wrapper for dispatching v1 JSON/TOML batches via `bilterm dispatch run`
# (Unix socket / BILTERM_SOCKET) or `curl` against `POST /rpc` (`--http`).

usage() {
    cat <<'EOF'
Usage: bilterm-dispatch.sh [OPTIONS] [FILE|-]

Options:
  -f, --file <PATH|->       Read dispatch batch spec from PATH or '-' for stdin (default: -)
      --http <URL>          Submit via HTTP POST <URL>/rpc instead of `bilterm dispatch run`
      --socket <PATH>       Override BILTERM_SOCKET for `bilterm dispatch run`
      --daemon-name <NAME>  Target a named daemon when using `bilterm dispatch run`
  -t, --token-file <PATH>   Bearer token file (or BILTERM_TOKEN_FILE)
      --bilterm <BIN>       Path to bilterm binary (or BILTERM_BIN, default: bilterm)
  -h, --help                Show this help message
EOF
}

HTTP_URL="${BILTERM_HTTP_URL:-}"
FILE_PATH=""
SOCKET_PATH=""
DAEMON_NAME=""
TOKEN_FILE="${BILTERM_TOKEN_FILE:-}"
BILTERM_BIN="${BILTERM_BIN:-bilterm}"

while [ "$#" -gt 0 ]; do
    case "$1" in
        -h|--help)
            usage
            exit 0
            ;;
        -f|--file)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: $1 requires a value" >&2; exit 2; }
            FILE_PATH="$2"
            shift 2
            ;;
        --file=*)
            FILE_PATH="${1#--file=}"
            shift
            ;;
        --http)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: --http requires a URL" >&2; exit 2; }
            HTTP_URL="$2"
            shift 2
            ;;
        --http=*)
            HTTP_URL="${1#--http=}"
            shift
            ;;
        --socket)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: --socket requires a path" >&2; exit 2; }
            SOCKET_PATH="$2"
            shift 2
            ;;
        --socket=*)
            SOCKET_PATH="${1#--socket=}"
            shift
            ;;
        --daemon-name)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: --daemon-name requires a name" >&2; exit 2; }
            DAEMON_NAME="$2"
            shift 2
            ;;
        --daemon-name=*)
            DAEMON_NAME="${1#--daemon-name=}"
            shift
            ;;
        -t|--token-file)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: $1 requires a path" >&2; exit 2; }
            TOKEN_FILE="$2"
            shift 2
            ;;
        --token-file=*)
            TOKEN_FILE="${1#--token-file=}"
            shift
            ;;
        --bilterm)
            [ "$#" -ge 2 ] || { echo "bilterm-dispatch.sh: --bilterm requires a binary path" >&2; exit 2; }
            BILTERM_BIN="$2"
            shift 2
            ;;
        --bilterm=*)
            BILTERM_BIN="${1#--bilterm=}"
            shift
            ;;
        --)
            shift
            if [ "$#" -gt 0 ]; then
                [ -z "$FILE_PATH" ] || { echo "bilterm-dispatch.sh: multiple input files specified" >&2; exit 2; }
                FILE_PATH="$1"
                shift
            fi
            [ "$#" -eq 0 ] || { echo "bilterm-dispatch.sh: unexpected arguments: $*" >&2; exit 2; }
            ;;
        -)
            [ -z "$FILE_PATH" ] || { echo "bilterm-dispatch.sh: multiple input files specified" >&2; exit 2; }
            FILE_PATH="-"
            shift
            ;;
        -*)
            echo "bilterm-dispatch.sh: unknown option '$1'" >&2
            usage >&2
            exit 2
            ;;
        *)
            [ -z "$FILE_PATH" ] || { echo "bilterm-dispatch.sh: multiple input files specified" >&2; exit 2; }
            FILE_PATH="$1"
            shift
            ;;
    esac
done

[ -n "$FILE_PATH" ] || FILE_PATH="-"

if [ -n "$SOCKET_PATH" ]; then
    export BILTERM_SOCKET="$SOCKET_PATH"
fi

encode_rpc_payload() {
    if command -v jq >/dev/null 2>&1; then
        jq -Rs '{jsonrpc: "2.0", id: 1, method: "dispatch.batch", params: {spec: .}}'
    elif command -v python3 >/dev/null 2>&1; then
        python3 -c 'import json, sys; print(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "dispatch.batch", "params": {"spec": sys.stdin.read()}}))'
    else
        awk '
        BEGIN {
            ORS = ""
            printf "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dispatch.batch\",\"params\":{\"spec\":\""
        }
        {
            if (NR > 1) printf "\\n"
            n = length($0)
            for (i = 1; i <= n; i++) {
                c = substr($0, i, 1)
                if (c == "\\") printf "\\\\"
                else if (c == "\"") printf "\\\""
                else if (c == "\r") printf "\\r"
                else if (c == "\t") printf "\\t"
                else printf "%s", c
            }
        }
        END {
            printf "\"}}\n"
        }'
    fi
}

if [ -n "$HTTP_URL" ]; then
    command -v curl >/dev/null 2>&1 || {
        echo "bilterm-dispatch.sh: 'curl' is required when --http is used" >&2
        exit 1
    }
    RPC_URL="${HTTP_URL%/}/rpc"
    if [ "$FILE_PATH" != "-" ] && [ ! -r "$FILE_PATH" ]; then
        echo "bilterm-dispatch.sh: cannot read '$FILE_PATH'" >&2
        exit 1
    fi
    TMP_PAYLOAD=$(umask 077 && mktemp "${TMPDIR:-/tmp}/bilterm-dispatch.XXXXXX")
    trap 'rm -f "$TMP_PAYLOAD"' EXIT
    trap 'rm -f "$TMP_PAYLOAD"; exit 129' HUP
    trap 'rm -f "$TMP_PAYLOAD"; exit 130' INT
    trap 'rm -f "$TMP_PAYLOAD"; exit 143' TERM
    if [ "$FILE_PATH" = "-" ]; then
        encode_rpc_payload >"$TMP_PAYLOAD"
    else
        encode_rpc_payload <"$FILE_PATH" >"$TMP_PAYLOAD"
    fi

    if [ -n "$TOKEN_FILE" ]; then
        [ -r "$TOKEN_FILE" ] || { echo "bilterm-dispatch.sh: cannot read token file '$TOKEN_FILE'" >&2; exit 1; }
        TOKEN=$(tr -d '\r\n' <"$TOKEN_FILE")
        ESCAPED_TOKEN=$(printf '%s\n' "$TOKEN" | sed 's/\\/\\\\/g; s/"/\\"/g')
        printf 'header = "Authorization: Bearer %s"\n' "$ESCAPED_TOKEN" | \
            curl -fsS -X POST "$RPC_URL" \
                -H "Content-Type: application/json" \
                --data-binary "@$TMP_PAYLOAD" \
                -K -
        exit "$?"
    else
        curl -fsS -X POST "$RPC_URL" \
            -H "Content-Type: application/json" \
            --data-binary "@$TMP_PAYLOAD"
        exit "$?"
    fi
fi

set -- dispatch run "$FILE_PATH"
if [ -n "$TOKEN_FILE" ]; then
    set -- --token-file "$TOKEN_FILE" "$@"
fi
if [ -n "$DAEMON_NAME" ]; then
    set -- --daemon-name "$DAEMON_NAME" "$@"
fi

exec "$BILTERM_BIN" "$@"
