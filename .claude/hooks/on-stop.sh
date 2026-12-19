#!/usr/bin/env bash
# Hook Stop : si des sources Rust ont changé, lance clippy puis les tests de
# bibliothèque. exit 2 = échec, Claude lit stderr et reprend ; exit 0 = arrêt
# autorisé. Abandon après 3 échecs consécutifs (le relancer avant de commiter).
set -u
cd "${CLAUDE_PROJECT_DIR:-.}" || { echo "on-stop: dossier projet introuvable" >&2; exit 2; }

sid=$(python3 -c 'import json,sys
try: print(json.load(sys.stdin).get("session_id","x"))
except Exception: print("x")' 2>/dev/null || echo x)
counter="/var/tmp/claude-on-stop-$(basename "$PWD")-${sid}.tries"

# Rien à vérifier si aucune source Rust n'est modifiée (simple question, docs...).
if [ -z "$(git status --porcelain -- '*.rs' '*Cargo.toml' 'Cargo.lock' 2>/dev/null)" ]; then
  rm -f "$counter"
  exit 0
fi

tries=$(cat "$counter" 2>/dev/null || echo 0)
if [ "$tries" -ge 3 ]; then
  rm -f "$counter"
  echo '{"systemMessage": "on-stop : 3 échecs de suite, abandon. Relancer clippy et les tests avant de commiter."}'
  exit 0
fi

log=$(mktemp -p /var/tmp claude-on-stop.XXXXXX)
if cargo clippy --workspace --all-targets --all-features --locked -- -D warnings >"$log" 2>&1 \
   && cargo test --workspace --lib --all-features --locked >>"$log" 2>&1; then
  rm -f "$counter" "$log"
  exit 0
fi

echo $((tries + 1)) >"$counter"
tail -n 80 "$log" >&2
rm -f "$log"
echo "on-stop : clippy ou tests en échec (essai $((tries + 1))/3), corriger avant de s'arrêter." >&2
exit 2
