#!/bin/bash
# Quotas de ChatGPT/Codex en JSON, au même format que claude-usage :
# {ok, t, s, sr, w, wr} (5 h et semaine en % utilisés, heures de remise à zéro).
# Demandés à « codex app-server », qui se connecte lui-même. Sans réponse : dernière mesure
# écrite par Codex dans ses sessions de ce PC.
#   --cache  ne demande rien, redonne le dernier chiffre
#   --frais  redemande au-delà d'une minute (sinon 5 min)
export LC_ALL=C
etat=${XDG_STATE_HOME:-$HOME/.local/state}/claude-usage/codex.json
age=300
[[ $1 == --frais ]] && age=60
mkdir -p "${etat%/*}"

montrer() { jq -c --argjson ok "$1" '. + {ok:$ok} | if .sr <= now then .s=0 else . end | if .wr <= now then .w=0 else . end' "$etat" 2>/dev/null || echo '{"ok":false}'; }

[[ $1 == --cache ]] && { montrer true; exit; }
exec 9>"$etat.verrou"
flock -w 12 9
[[ -s $etat ]] && (( EPOCHSECONDS - $(stat -c %Y "$etat") < age )) && { montrer true; exit; }

serveur() {
    command -v codex >/dev/null || return
    local tube
    coproc C { exec timeout 10 nice -n 19 codex app-server 2>/dev/null 9>&-; }
    tube=$C_PID
    printf '%s\n' '{"id":1,"method":"initialize","params":{"clientInfo":{"name":"claude-usage","version":"1"}}}' \
        '{"method":"initialized"}' '{"id":2,"method":"account/rateLimits/read"}' >&"${C[1]}"
    grep -m1 '"id":2' <&"${C[0]}"
    kill "$tube" 2>/dev/null
}

sessions() {
    cd "${CODEX_HOME:-$HOME/.codex}/sessions" 2>/dev/null || return
    shopt -s nullglob
    local f fichiers=([0-9][0-9][0-9][0-9]/[0-9][0-9]/[0-9][0-9]/rollout-*.jsonl)
    (( ${#fichiers[@]} )) || return
    ls -1t -- "${fichiers[@]}" | head -n 8 | while IFS= read -r f; do
        tail -c 1048576 -- "$f" | grep -F '"payload":{"type":"token_count"' | tail -n 8
    done
}

neuf=$(serveur | jq -c '.result.rateLimits | [.primary,.secondary] | map(select(. != null))
    | {t:(now|floor)} + (map(select(.windowDurationMins==300))[0]   | if . then {s:(.usedPercent|round),sr:.resetsAt} else {} end)
                      + (map(select(.windowDurationMins==10080))[0] | if . then {w:(.usedPercent|round),wr:.resetsAt} else {} end)
    | select(.w != null)' 2>/dev/null)
ok=true
if [[ -z $neuf ]]; then
    ok=false
    neuf=$(sessions | jq -Rsc '[split("\n")[] | fromjson? | select(.payload.rate_limits.limit_id=="codex")
        | {t:(.timestamp|sub("\\.[0-9]+";"")|fromdateiso8601), l:.payload.rate_limits}] | max_by(.t) | select(.)
        | .t as $t | [.l.primary,.l.secondary] | map(select(. != null))
        | {t:$t} + (map(select(.window_minutes==300))[0]   | if . then {s:(.used_percent|round),sr:.resets_at} else {} end)
                 + (map(select(.window_minutes==10080))[0] | if . then {w:(.used_percent|round),wr:.resets_at} else {} end)' 2>/dev/null)
    # Garder l'ancien chiffre s'il est plus récent que celui des sessions.
    [[ -n $neuf ]] && jq -e --argjson n "$neuf" '.t >= $n.t' "$etat" >/dev/null 2>&1 && neuf=
fi
[[ -n $neuf ]] && printf '%s\n' "$neuf" > "$etat.neuf" && mv "$etat.neuf" "$etat"
montrer "$ok"
