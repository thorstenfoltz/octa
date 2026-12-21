#!/usr/bin/env bash
# Start the test servers and load samples/tables/products.csv into each one,
# with Octa itself. See README.md.
#
#   ./up.sh                    every default server
#   ./up.sh postgres mongodb   only these
#   ./up.sh --heavy oracle     include the heavy ones (Oracle, SAP HANA, Exasol)
#
# The Octa binary is $OCTA, else `octa` on PATH, else target/release/octa.
# Your own settings are never touched: the connections are made in a fresh
# config folder, which is deleted at the end.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
table="$repo/samples/tables/products.csv"

compose=(docker compose -f "$here/compose.yaml")
if [ "${1:-}" = "--heavy" ]; then
  compose+=(--profile heavy)
  shift
fi

octa=${OCTA:-$(command -v octa || true)}
octa=${octa:-$repo/target/release/octa}
if [ ! -x "$octa" ]; then
  echo "No Octa binary found: set OCTA, put octa on PATH, or run cargo build --release." >&2
  exit 1
fi

"${compose[@]}" up -d --wait "$@"

if [ "$#" -gt 0 ]; then
  services=("$@")
else
  mapfile -t services < <("${compose[@]}" ps --services --status running)
fi

config=$(mktemp -d)
trap 'rm -rf -- "$config"' EXIT
export OCTA_CONFIG_DIR="$config"
# Secrets go into that folder too, never into your system keyring.
export OCTA_NO_KEYRING=1

# Per server: connection spec, secret, target table, write mode.
setting() {
  case $1 in
    postgres) echo "kind=postgres,host=127.0.0.1,port=55432,database=postgres,user=postgres|octa_test_pw|public.products|replace" ;;
    mysql) echo "kind=mysql,host=127.0.0.1,port=53306,database=octa,user=root|octa_test_pw|octa.products|replace" ;;
    mariadb) echo "kind=mysql,host=127.0.0.1,port=53307,database=octa,user=root|octa_test_pw|octa.products|replace" ;;
    mssql) echo "kind=mssql,host=127.0.0.1,port=51433,database=master,user=sa|Octa_test_pw1|dbo.products|replace" ;;
    clickhouse) echo "kind=clickhouse,host=http://127.0.0.1,port=58123,database=default,user=octa|octa_test_pw|default.products|replace" ;;
    trino) echo "kind=trino,host=http://127.0.0.1,port=58088,database=memory,user=octa||default.products|replace" ;;
    # Both ignore the password (insecure mode, trust sign-in), but Octa
    # needs one stored for a password sign-in.
    cockroachdb) echo "kind=cockroachdb,host=127.0.0.1,port=56257,database=defaultdb,user=root|any|public.products|replace" ;;
    yugabytedb) echo "kind=yugabytedb,host=127.0.0.1,port=55433,database=yugabyte,user=yugabyte|any|public.products|replace" ;;
    mongodb) echo "kind=mongodb,host=127.0.0.1,port=57017,user=octa|octa_test_pw|octa.products|replace" ;;
    cassandra) echo "kind=cassandra,host=127.0.0.1,port=59042,database=octa||octa.products|append" ;;
    elasticsearch) echo "kind=elasticsearch,host=http://127.0.0.1:59200,port=59200||main.products|replace" ;;
    opensearch) echo "kind=opensearch,host=http://127.0.0.1:59201,port=59201||main.products|replace" ;;
    dynamodb) echo "kind=dynamodb,host=127.0.0.1,port=58000||main.products|replace" ;;
    # The emulator takes any account key; this is base64 for octa_test_key.
    cosmosdb) echo "kind=cosmosdb,host=127.0.0.1,port=58081,database=octa|b2N0YV90ZXN0X2tleQ==|octa.products|replace" ;;
    firestore) echo "kind=firestore,host=127.0.0.1,port=58080,database=octa-local||(default).products|replace" ;;
    oracle) echo "kind=oracle,host=127.0.0.1,port=51521,database=FREEPDB1,user=octa|octa_test_pw|OCTA.products|replace" ;;
    hana) echo "kind=hana,host=127.0.0.1,port=39041,user=SYSTEM|Octa_test_pw1|SYSTEM.products|replace" ;;
    # Exasol, like Oracle, folds an unquoted name to upper case.
    exasol) echo "kind=exasol,host=127.0.0.1,port=58563,user=sys|exasol|OCTA.products|replace" ;;
    *) return 1 ;;
  esac
}

# What a server needs before Octa can write the table.
prepare() {
  case $1 in
    # CQL creates a table only with a primary key, which Octa cannot choose.
    cassandra)
      "${compose[@]}" exec -T cassandra cqlsh -e "
        CREATE KEYSPACE IF NOT EXISTS octa
          WITH replication = {'class': 'SimpleStrategy', 'replication_factor': 1};
        CREATE TABLE IF NOT EXISTS octa.products (
          id bigint PRIMARY KEY, product text, category text, price double,
          in_stock boolean, released date, rating double, note text);"
      ;;
    exasol) "$octa" --db exasol --db-query "CREATE SCHEMA IF NOT EXISTS octa" >/dev/null ;;
  esac
}

# Save the connection, prepare the server, write the table. (`set -e` does
# not apply inside an `if`, hence the explicit returns.)
load() {
  local svc=$1 spec=$2 secret=$3 target=$4 mode=$5
  if [ -n "$secret" ]; then
    OCTA_SECRET=$secret "$octa" --add-connection "$spec,name=$svc,allow_writes=true" \
      --secret-env OCTA_SECRET || return 1
  else
    "$octa" --add-connection "$spec,name=$svc,allow_writes=true" || return 1
  fi
  prepare "$svc" || return 1
  "$octa" --db "$svc" --db-write-table "$target" "$table" --db-write-mode "$mode"
}

loaded=()
failed=()
for svc in "${services[@]}"; do
  if ! line=$(setting "$svc"); then
    echo "Skipping $svc: no connection settings for it in up.sh." >&2
    continue
  fi
  IFS='|' read -r spec secret target mode <<<"$line"
  echo "== $svc"
  if load "$svc" "$spec" "$secret" "$target" "$mode"; then
    loaded+=("$svc")
  else
    failed+=("$svc")
  fi
done

echo
echo "Servers with the table products loaded:"
for svc in "${loaded[@]}"; do
  IFS='|' read -r spec secret target _ <<<"$(setting "$svc")"
  echo
  echo "$svc: $spec${secret:+, password $secret}, table $target"
  if [ -n "$secret" ]; then
    echo "  OCTA_SECRET='$secret' octa --add-connection \"$spec,name=$svc\" --secret-env OCTA_SECRET"
  else
    echo "  octa --add-connection \"$spec,name=$svc\""
  fi
done

if [ "${#failed[@]}" -gt 0 ]; then
  echo
  echo "Could not load: ${failed[*]} (see the output above)." >&2
  exit 1
fi
