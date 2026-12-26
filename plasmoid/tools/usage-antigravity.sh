#!/bin/bash
# Quota d'Antigravity en JSON : {ok, t, groupes:[{nom, vide, retour, bon, refus}]}, un groupe par famille de modèles.
# Google n'écrit aucun pourcentage sur le disque : on lit seulement, dans les conversations de ce PC, le
# refus « quota reached … Resets in 105h55m35s ». Une réponse plus récente du même groupe l'annule.
# Le pourcentage existe dans « agy usage --json », mais Google refuse qu'une appli l'appelle toute seule avec un
# forfait personnel (discuss.ai.google.dev/t/203369, 23/11/2026) : ne pas le brancher ici.
# Aucun jeton lu, aucun réseau. Rien n'est relu tant qu'aucune conversation ne bouge.
export LC_ALL=C
d=${ANTIGRAVITY_DONNEES:-$HOME/.gemini/antigravity}
dossier=${XDG_STATE_HOME:-$HOME/.local/state}/claude-usage
etat=$dossier/antigravity-$HOSTNAME.json
mkdir -p "$dossier"
marque=$(stat -c %Y "$d"/conversation_summaries.db{,-wal} 2>/dev/null | sort -n | tail -1)

if [[ $(jq -r .marque "$etat" 2>/dev/null) != "$marque" ]]; then
    find "$d/brain" -path '*/logs/transcript.jsonl' -mtime -8 -printf '%T@ %p\n' | sort -rn | head -n 40 | while read -r _ f; do
        id=${f#"$d/brain/"}; id=${id%%/*}
        # les réponses obtenues : une ligne par groupe
        tail -c 300000 "$f" | grep '"PLANNER_RESPONSE"' | jq -Rc 'fromjson? | select(.model and .created_at)
            | {g:(if .model|startswith("gemini") then "Gemini" else "Claude et GPT" end), bon:(.created_at|sub("\\.[0-9]+";"")|fromdateiso8601)}' | tail -n 60
        # le refus, s'il est la dernière étape
        quand=$(tail -n 1 "$f" | jq -r '.created_at | sub("\\.[0-9]+";"") | fromdateiso8601' 2>/dev/null) || continue
        dit=$(sqlite3 -readonly "file:$d/conversations/$id.db" "select hex(step_payload) from steps where step_type=17 and idx=(select max(idx) from steps)" 2>/dev/null \
            | xxd -r -p | grep -aoE '(Individual|Third-party) quota reached.*Resets in ([0-9]+[hms])+' | head -n 1)
        [[ -n $dit ]] || continue
        s=0; reste=${dit##*Resets in }
        while [[ $reste =~ ^([0-9]+)([hms])(.*)$ ]]; do
            case ${BASH_REMATCH[2]} in h) k=3600;; m) k=60;; s) k=1;; esac
            s=$((s + BASH_REMATCH[1] * k)); reste=${BASH_REMATCH[3]}
        done
        g=Gemini; [[ $dit == Third* ]] && g="Claude et GPT"
        jq -nc --arg g "$g" --argjson q "$quand" --argjson s "$s" '{g:$g, refus:$q, retour:($q+$s)}'
    done | jq -sc --arg m "$marque" '{marque:$m, groupes:[("Gemini","Claude et GPT") as $g | map(select(.g==$g))
        | {nom:$g, bon:(map(.bon // 0)|max // 0)} + ((map(select(.refus))|max_by(.refus)) // {} | {refus,retour})]}' > "$etat.neuf" \
        && mv "$etat.neuf" "$etat"
fi
compgen -G "$dossier/antigravity-*.json" >/dev/null || { echo '{"ok":false}'; exit; }
jq -sc '[.[].groupes[]] as $g | [("Gemini","Claude et GPT") as $n | $g | map(select(.nom==$n and ((.bon // 0) > 0 or .refus)))
    | select(length > 0) | (map(.bon)|max) as $bon | (max_by(.refus // 0)) as $r
    | (($r.retour // 0) > now and $r.refus > $bon) as $v | {nom:$n, vide:$v, retour:(if $v then $r.retour else 0 end), bon:$bon, refus:($r.refus // 0)}]
    | {ok:(length > 0), t:(now|floor), groupes:.}' "$dossier"/antigravity-*.json 2>/dev/null || echo '{"ok":false}'
