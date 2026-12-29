// Widget « Usage Claude » : session 5 h + semaine (anneaux), consommation du PC en watts,
// température du processeur (clic dessus = tableau de bord des capteurs), et une flèche
// qui replie / déplie ces quatre valeurs.
// Économie : aucune animation. Le panneau n'est redessiné que quand une valeur
// affichée change vraiment (hystérésis), jamais « à chaque image ». Replié : plus
// aucune lecture de watts ni de température (l'usage Claude continue, pour les notifs).
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.plasma.plasma5support as P5Support
import org.kde.plasma.core as PlasmaCore
import org.kde.kirigami as Kirigami

Contenu {
    id: root

    // ───────────── Repli (flèche) ─────────────
    readonly property bool collapsed: Plasmoid.configuration.collapsed
    function toggleCollapsed() {
        if (collapsed) refresh(true)  // déplier = actualiser aussi l'usage Claude
        else expanded = false
        Plasmoid.configuration.collapsed = !collapsed
    }
    onCollapsedChanged: if (!collapsed) { ema = -1; lastE = -1 }   // watts : repartir de la mesure fraîche

    // Un seul panneau à la fois : celui de la valeur cliquée (watts, température ou usage Claude).
    property string panneau: "temps"
    function ouvrir(p) {
        if (expanded && panneau === p) { expanded = false; return }
        panneau = p
        if (p === "claude") { chargerProjets(); gpt.charger(); anti.charger() }
        expanded = true
    }

    // Comptes affichés dans la barre, séparés par des virgules (« deux » : réglage d'avant Antigravity).
    readonly property var tousComptes: ["claude", "chatgpt", "antigravity"]
    readonly property var sources: Plasmoid.configuration.source.replace("deux", "claude,chatgpt").split(",")
    readonly property bool voitClaude: sources.includes("claude")
    readonly property bool voitGpt: sources.includes("chatgpt")
    readonly property bool voitAnti: sources.includes("antigravity")
    function sourceSuivante() {
        const i = sources.length > 1 ? 0 : tousComptes.indexOf(sources[0]) + 1
        Plasmoid.configuration.source = i < tousComptes.length ? tousComptes[i] : tousComptes.join(",")
    }
    function basculerSource(s) {
        const l = tousComptes.filter(x => sources.includes(x) !== (x === s))
        if (l.length) Plasmoid.configuration.source = l.join(",")
    }
    Gpt { id: gpt; actif: root.voitGpt }
    Antigravity { id: anti; actif: root.voitAnti }

    // ───────────── Où part la semaine ─────────────
    // claude-usage --projets lancé à l'ouverture du panneau seulement (il ne relit que ce qui
    // s'est ajouté aux conversations).
    property var projets: null
    function chargerProjets() { projetsSrc.connectSource(cmd + " --projets --json") }
    function teinte(rgb) {
        if (!rgb) return Qt.rgba(0.45, 0.45, 0.5, 1)
        const c = String(rgb).split(",")
        return Qt.rgba(c[0] / 255, c[1] / 255, c[2] / 255, 1)
    }
    function fr1(x) { return Number(x).toLocaleString(Qt.locale(), "f", 1) }

    // ───────────── Usage Claude ─────────────
    readonly property string cmd: '"$HOME/.local/bin/claude-usage"'
    // Le script est interrogé toutes les 5 min : c'est lui qui décide s'il faut rappeler l'API
    // (5 à 15 min sans chiffre des fenêtres Claude, 1 min après un clic). Entre deux, guetter()
    // voit les chiffres des fenêtres. Sans lecture directe, pas de guet : toutes les minutes.
    readonly property int pollMs: xhrOk ? 5 * 60000 : 60000

    property int session: -1
    property int week: -1
    property var est: null           // quand la semaine sera pleine, au rythme actuel
    property real sessionReset: 0
    property real weekReset: 0
    property real updated: 0
    property bool stale: false
    property bool vieux: false       // le chiffre a plus de 30 min
    property string error: ""
    property real lastRun: 0

    function pct(v) { return v < 0 ? "– %" : v + " %" }
    function nombre(v) { return v < 0 ? "–" : String(v) }
    function hour(t) { return new Date(t * 1000).toLocaleTimeString(Qt.locale(), "HH:mm") }
    function day(t) { return new Date(t * 1000).toLocaleString(Qt.locale(), "dddd d MMM 'à' HH:mm") }
    function jour(t) { return new Date(t * 1000).toLocaleString(Qt.locale(), "ddd d 'à' HH:mm") }
    function age(t, maintenant) {
        const s = maintenant / 1000 - t
        return s < 90 ? "à l'instant"
             : s < 5400 ? "il y a " + Math.round(s / 60) + " min"
             : s < 172800 ? "il y a " + Math.round(s / 3600) + " h"
             : "il y a " + Math.floor(s / 86400) + " j"
    }
    function vieillir() { vieux = updated > 0 && Date.now() / 1000 - updated > 1800 }

    function refresh(clic) {
        peindreHorloge()
        lastRun = Date.now()
        exec.connectSource(cmd + (clic ? " --frais" : ""))
        if (clic && voitGpt) gpt.charger("--frais")
        if (clic && voitAnti) anti.charger()
    }

    // Les fenêtres Claude déposent leurs chiffres dans un petit fichier. On le relit toutes les
    // 15 s (lecture directe, aucun programme lancé) et le script n'est lancé que s'il a bougé.
    property string feed: ""
    property real feedVu: 0
    property int tours: 0
    function guetter() {
        vieillir()
        if (!feed || ++tours % 5) return
        readFile(feed, txt => {
            let t = 0
            try { t = JSON.parse(txt).t } catch (e) {}
            if (t > updated && t !== feedVu) { feedVu = t; refresh() }
        })
    }

    function handle(out, cache) {
        let d
        try { d = JSON.parse(out) } catch (e) { d = { ok: false, e: "script claude-usage introuvable" } }
        if (d.s !== undefined) {
            session = d.s; week = d.w
            sessionReset = d.sr; weekReset = d.wr
            updated = d.t
            est = d.est || null
        }
        stale = !d.ok
        error = d.e || ""
        if (d.f) feed = d.f
        vieillir()
        if (cache) return   // dernier chiffre connu, affiché au démarrage avant la vraie réponse
        poll.restart()

        // Après un échec, le script dit dans combien de secondes il réessaiera (20 s sans réseau,
        // 5 min après « trop de requêtes », le double à chaque échec de suite) : on revient à ce
        // moment-là, sauf si l'interrogation normale tombe avant.
        if (!d.ok && d.n > 0 && d.n * 1000 < poll.interval) {
            retry.interval = (d.n + 2) * 1000
            retry.restart()
        } else {
            retry.stop()
        }

        // Une seule minuterie, calée sur la prochaine réinitialisation : notif à l'heure pile.
        const now = Date.now() / 1000
        const next = [sessionReset, weekReset].filter(t => t > now)
        if (next.length) {
            resetTimer.interval = Math.min((Math.min(...next) - now + 20) * 1000, 2000000000)
            resetTimer.restart()
        } else {
            resetTimer.stop()
        }
    }

    // ───────────── Watts ─────────────
    // psys = compteur d'énergie de toute la plateforme (précis, marche aussi sur secteur,
    // mais lisible seulement si autorisé). Sinon : batterie (vraie conso totale quand on est sur batterie).
    readonly property string psysPath: "/sys/class/powercap/intel-rapl:1/energy_uj"
    readonly property string pucePath: "/sys/class/powercap/intel-rapl:0/energy_uj"
    readonly property string batPath: "/sys/class/power_supply/BAT0/uevent"
    readonly property string powerCmd: "cat " + batPath + " " + psysPath + " " + pucePath
    property bool xhrOk: true        // lecture directe dans plasmashell (QML_XHR_ALLOW_FILE_READ=1)
    property bool psysOk: true
    property real psysRetryAt: 0
    property real lastE: -1
    property real lastPuce: -1
    property real lastT: 0
    property int refus: 0            // mesures impossibles à la suite
    property real releveAt: 0
    property bool releveOuvert: false
    property bool enCharge: false
    property real ema: -1
    property real watts: -1          // valeur affichée
    property string powerSource: ""  // "psys" | "battery" | "fige" | "ac"
    property real wattsPeak: -1
    property real wattsPeakAt: 0

    function fmtW(w) {
        if (w < 0) return "– W"
        return (w < 10 ? w.toLocaleString(Qt.locale(), 'f', 1) : Math.round(w).toString()) + " W"
    }

    function push(w) {
        ema = ema < 0 ? w : ema + 0.5 * (w - ema)
        if (ema > wattsPeak) { wattsPeak = ema; wattsPeakAt = Date.now() }
        // Hystérésis : on ne change l'affichage (donc on ne redessine) que si l'écart se voit.
        if (watts < 0 || Math.abs(ema - watts) >= (ema < 10 ? 0.2 : 1)) watts = ema
    }

    // Faux : prendre la batterie à la place. Par périodes psys n'avance presque plus (0,1 W pendant un anime
    // le 22/12, moins que la puce seule) : une valeur impossible (sous 2 W, sous la puce, au-dessus de 100 W)
    // n'est jamais montrée.
    function onPsys(now, psysText, puceText) {
        const dt = (now - lastT) * 1000
        const e = psysText ? Number(psysText) : -1
        const p = puceText ? Number(puceText) : -1
        const suite = lastE >= 0 && e >= lastE && dt > 0 && dt < 1e7
        const w = (e - lastE) / dt
        const puce = lastPuce >= 0 && p >= lastPuce ? (p - lastPuce) / dt : 0
        lastE = e; lastPuce = p; lastT = now
        if (e < 0) return false
        if (!suite) return refus === 0
        if (w >= 2 && w >= puce && w <= 100) {
            if (releveOuvert) { releveOuvert = false; releve.connectSource(detailCmd + " --releve repris") }
            refus = 0
            powerSource = "psys"
            push(w)
            return true
        }
        refus++
        if (refus === 3 && now - releveAt > 600000) {
            releveAt = now
            releveOuvert = true
            releve.connectSource(detailCmd + " --releve refus")
        }
        return refus < 3 && watts >= 0
    }

    function onBattery(batText) {
        const st = (batText.match(/POWER_SUPPLY_STATUS=(.*)/) || [])[1]
        const p = Number((batText.match(/POWER_SUPPLY_POWER_NOW=(\d+)/) || [])[1])
        enCharge = st === "Charging"
        if (st === "Discharging" && p > 0) {
            powerSource = "battery"
            push(p / 1e6)
        } else {
            powerSource = refus > 0 ? "fige" : "ac"
            ema = -1
            watts = -1
        }
    }

    property int xhrPending: 0
    function readFile(path, cb) {
        xhrPending++
        const x = new XMLHttpRequest()
        x.onreadystatechange = () => {
            if (x.readyState === XMLHttpRequest.DONE) { xhrPending--; cb(x.status === 200 ? x.responseText : "") }
        }
        x.open("GET", "file://" + path)
        x.send()
    }

    function readBattery() {
        readFile(batPath, b => {
            if (!b) { xhrOk = false; return }  // lecture directe interdite : on passe au mode « cat »
            onBattery(b)
        })
    }

    function sample() {
        // La lecture précédente n'a jamais répondu : lecture directe interdite -> mode « cat ».
        if (xhrPending > 0) { xhrOk = false; return }
        if (psysOk || Date.now() >= psysRetryAt) {
            readFile(psysPath, t => {
                const lu = Date.now()
                psysOk = !!t
                if (!t) psysRetryAt = lu + 30000
                readFile(pucePath, u => { if (!onPsys(lu, t, u)) readBattery() })
            })
        } else {
            readBattery()
        }
    }

    // ───────────── Détail des watts (panneau ouvert seulement) ─────────────
    // watts-detail (Rust, ~/.local/src/glime-demons) : compteurs d'énergie de la puce,
    // temps processeur par appli (cgroups) et temps de carte graphique (fdinfo).
    readonly property string detailCmd: '"$HOME/.local/bin/watts-detail"'
    property var detail: null
    property real detailAt: 0

    function fmtPart(w) {
        if (w === null || w === undefined || w < 0) return "– W"
        if (w < 0.05) return "< 0,1 W"
        return (w < 10 ? w.toLocaleString(Qt.locale(), 'f', 1) : Math.round(w).toString()) + " W"
    }
    function fmtPct(v) {
        if (v < 0.05) return "0 %"
        return (v < 10 ? v.toLocaleString(Qt.locale(), 'f', 1) : Math.round(v).toString()) + " %"
    }
    function duree(h) {
        const min = Math.round(h * 60)
        return min < 60 ? min + " min" : Math.floor(min / 60) + " h " + String(min % 60).padStart(2, "0")
    }

    readonly property bool puceDetaillee: !!detail && detail.core !== null && detail.uncore !== null
    readonly property var parts: {
        const d = detail
        if (!d) return []
        const r = []
        // La mémoire a son propre compteur, hors de la puce.
        const dram = d.dram || 0
        if (puceDetaillee && d.pkg !== null) {
            r.push({ label: "Processeur", w: d.core })
            r.push({ label: "Carte graphique", w: d.uncore })
            r.push({ label: "Reste de la puce", w: Math.max(0, d.pkg - d.core - d.uncore) })
        } else if (d.pkg !== null) {
            r.push({ label: "Puce", w: d.pkg })
        }
        if (d.dram !== null) r.push({ label: "Mémoire", w: dram })
        if (d.psys !== null && d.pkg !== null) r.push({ label: "Écran, Wi-Fi, SSD…", w: Math.max(0, d.psys - d.pkg - dram) })
        return r
    }

    readonly property var cellules: {
        const c = []
        for (const a of (detail ? detail.applis : [])) {
            c.push({ t: a.n + (a.k > 1 ? " ×" + a.k : ""), nom: true })
            c.push({ t: fmtPct(a.cpu), nom: false })
            c.push({ t: a.gpu > 0 ? fmtPct(a.gpu) : "–", nom: false })
            c.push({ t: a.w === null ? "–" : "≈ " + fmtPart(a.w), nom: false })
        }
        return c
    }

    readonly property string batterieTexte: {
        const b = detail ? detail.bat : null
        if (!b) return ""
        const modes = { Long_Life: "mode conservation", Standard: "mode normal", Fast: "mode rapide" }
        let t = "Batterie : " + b.pct + " % · "
        if (b.etat === "Discharging")
            t += "sur batterie" + (b.heures !== null ? ", reste ≈ " + duree(b.heures) : "")
        else if (b.etat === "Charging")
            t += "en charge" + (b.heures !== null ? ", pleine dans ≈ " + duree(b.heures) : "")
        else if (b.etat === "Full")
            t += "pleine"
        else
            t += b.secteur ? "sur secteur, ne charge pas" : "ne charge pas"
        return t + (modes[b.mode] ? " (" + modes[b.mode] + ")" : "")
    }

    // ───────────── Températures ─────────────
    // Lues seulement si les valeurs sont dépliées, ou si le tableau de bord est ouvert.
    Temps {
        id: temps
        open: root.expanded && root.panneau === "temps"
        active: !root.collapsed || root.expanded
    }

    // ───────────── Couleurs ─────────────
    readonly property color dim: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.35)
    readonly property color discret: Kirigami.Theme.disabledTextColor  // remises à zéro et notes : plus sombre que les titres
    readonly property real secondary: 0.7       // opacité des textes secondaires du tableau
    // Rien d'écrit en dur (règle du 23/12) : les dessins prennent la couleur du thème (rouge, bleu, blanc ou violet),
    // comme les chiffres posés à côté d'une icône dans la barre ; le blanc du texte reste pour les cartes et l'intérieur
    // des anneaux. Les alertes gardent les leurs.
    readonly property color dessin: Kirigami.Theme.highlightColor
    readonly property color texte: Kirigami.Theme.textColor
    readonly property color track: Qt.alpha(dessin, 0.25)
    // « l'heure aussi » à la couleur du thème (23/12)
    readonly property color heure: Kirigami.Theme.highlightColor
    onHeureChanged: peindreHorloge()
    function level(v) {
        return v < 0 ? dim
             : v >= 85 ? Kirigami.Theme.negativeTextColor
             : v >= 50 ? Kirigami.Theme.neutralTextColor
             : dessin
    }
    // Watts et températures (ses mots du 23/12) : vert en bas, jaune au milieu, rouge seulement en haut, quel que soit le
    // capteur. Couleurs fixes : dans le thème rouge, le « vert » de Plasma est rose et son rouge d'alerte est celui du
    // thème. Seuils des températures : contents/code/sensors.sh, un couple par capteur ; watts : ici.
    readonly property color vert: "#2ecc71"
    readonly property color jaune: "#ffbe3c"
    readonly property color rouge: "#ff4b2b"
    readonly property color fondAlerte: "#a80f1f"   // dans la barre, l'alerte est une pastille pleine à texte blanc
    readonly property var seuilsWatts: [8, 18]
    readonly property var capteurCpu: temps.sensors.find(s => s.path === temps.cpuPath) ?? ({ warn: Infinity, hot: Infinity })
    function chaleur(v, tiede, chaud) { return v < 0 ? dim : v > chaud ? rouge : v > tiede ? jaune : vert }
    readonly property bool wattsHauts: watts > seuilsWatts[1]
    readonly property bool cpuChaud: temps.shown > capteurCpu.hot && temps.ready
    readonly property color eclair: chaleur(watts, seuilsWatts[0], seuilsWatts[1])
    function thermometre(v) { return chaleur(v, capteurCpu.warn, capteurCpu.hot) }

    // Horloge de KDE (compilée, sans réglage de couleur) : on repeint ses textes dans la
    // barre, comme Panel Colorizer, mais sans minuterie ni processus. Le calendrier qui
    // s'ouvre au clic est une autre fenêtre : il garde ses couleurs.
    readonly property Item grille: {
        let p = root.parent
        while (p && !(p instanceof GridLayout)) p = p.parent
        return p
    }
    function peindreHorloge() {
        if (!grille) return
        for (let i = 0; i < grille.children.length; i++) {
            const c = grille.children[i]
            if (c.applet?.plasmoid?.pluginName === "org.kde.plasma.digitalclock") { peindre(c); serrer(c) }
        }
    }
    function peindre(item) {
        for (let i = 0; i < item.children.length; i++) {
            const c = item.children[i]
            if (c instanceof Text) c.color = heure
            peindre(c)
        }
    }
    // KDE laisse 8 px de vide autour de l'heure, en plus des marges de la barre : 2 ôtés à gauche et 4 à droite, pour
    // le même écart qu'entre les autres icônes. Rien ne bouge si une version de Plasma change ce nom.
    property Item heureVue: null
    readonly property Item heureTexte: heureVue ? heureVue.children[0] : null
    function serrer(item) {
        if (item.objectName === "digital-clock-compactrepresentation") { heureVue = item; ajusterHeure(); return }
        for (let i = 0; i < item.children.length; i++) serrer(item.children[i])
    }
    function ajusterHeure() {
        if (!heureTexte || heureTexte.width < 20) return
        heureTexte.x = -2
        heureVue.Layout.minimumWidth = heureTexte.width - 6
        heureVue.Layout.maximumWidth = heureTexte.width - 6
    }
    Connections { target: root.heureTexte; function onWidthChanged() { root.ajusterHeure() } }
    Connections { target: root.grille; function onChildrenChanged() { horlogeTimer.restart() } }
    Timer { id: horlogeTimer; interval: 2000; onTriggered: root.peindreHorloge() }

    // ───────────── Capot fermé = écran éteint seulement ─────────────
    readonly property string capotCmd: '"$HOME/.local/bin/capot-ecran"'
    property bool capotEcran: false
    property bool capotOccupe: false
    function basculerCapot() {
        if (capotOccupe) return
        capotOccupe = true
        capot.connectSource(capotCmd + (capotEcran ? " off" : " on") + "; " + capotCmd + " etat")
    }

    // ───────────── Bulles d'aide : une par élément, pas de bulle commune ─────────────
    // L'âge du chiffre est recalculé à l'ouverture de chaque bulle (bulleVue).
    property real bulleVue: 0
    readonly property string majTexte: (updated ? "Relevé " + age(updated, bulleVue) : "")
        + (error ? (updated ? " · " : "Erreur : ") + error : "")
    readonly property string pasMesurable: enCharge ? "Pas mesurable en charge" : "Pas mesurable sur secteur"
    readonly property string bulleWatts:
        (powerSource === "psys" ? "Capteur psys (toute la machine)"
         : powerSource === "battery" ? "Batterie (conso totale)" + (refus > 0 ? ", capteur psys figé" : "")
         : powerSource === "fige" ? pasMesurable + " : le capteur de la machine est figé"
         : "Sur secteur, capteur psys non autorisé")
        + (wattsPeak >= 0 ? "\nPic : " + fmtW(wattsPeak) + " à " + temps.hour(wattsPeakAt) : "")
        + "\nClic : ce qui consomme"
    readonly property string bulleTemps:
        (temps.peak >= 0 ? "Pic : " + temps.fmt(temps.peak) + " à " + temps.hour(temps.peakAt) + "\n" : "")
        + "Clic : tableau de bord des capteurs"
    readonly property string bulleSession:
        (sessionReset ? "Réinitialisée à " + hour(sessionReset) + "\n" : "") + (majTexte ? majTexte + "\n" : "")
        + bulleClic
    readonly property string bulleSemaine:
        (weekReset ? "Réinitialisée " + day(weekReset) + "\n" : "") + (majTexte ? majTexte + "\n" : "")
        + bulleClic
    readonly property string bulleClic: "Clic : actualiser et voir le détail\nClic du milieu : un seul compte, ou tous"
    function bulleGpt(reset) {
        return [reset, gpt.updated ? "Relevé " + age(gpt.updated, bulleVue) : "", gpt.ok ? "" : "Pas de réponse de Codex", bulleClic]
            .filter(Boolean).join("\n")
    }
    function motAnti(g) {
        return g.nom + " : " + (g.vide ? "vide (refus du " + jour(g.refus) + "), de retour " + jour(g.retour)
                                       : "pas vide, dernière réponse " + jour(g.bon))
    }
    readonly property string sansPourcent: "Pourcentage : Google ne le montre que dans Antigravity, page Settings"
    readonly property string bulleAnti: anti.groupes.map(motAnti)
        .concat(anti.raison ? "Pas lisible : " + anti.raison : sansPourcent, bulleClic).join("\n")
    readonly property string bulleCapot: capotEcran
        ? "Capot fermé : le PC reste allumé, écran éteint.\nClic : remettre la mise en veille"
        : "Capot fermé : le PC se met en veille.\nClic : garder le PC allumé, écran éteint seulement"
    readonly property string bulleFleche: collapsed
        ? [voitClaude && "Claude : " + pct(session) + " sur 5 h, " + pct(week) + " de la semaine",
           voitGpt && "ChatGPT : " + pct(gpt.session) + " sur 5 h, " + pct(gpt.week) + " de la semaine",
           voitAnti && anti.principal && "Antigravity : " + motAnti(anti.principal),
           voitClaude && majTexte].filter(Boolean).join("\n")
          + "\nClic : afficher (et actualiser) l'usage, les watts, la température et le capot"
        : "Clic : cacher l'usage, les watts, la température et le capot"

    preferredRepresentation: compactRepresentation
    Plasmoid.icon: "chronometer"
    toolTipMainText: ""
    toolTipSubText: ""
    toolTipTextFormat: Text.PlainText

    component Bolt: Shape {
        id: b
        property color color
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            fillColor: b.color
            strokeColor: "transparent"
            scale: Qt.size(b.width / 10, b.height / 16)
            PathSvg { path: "M6.6 0 L0.6 9.2 L4.6 9.2 L3.2 16 L9.4 6.4 L5.4 6.4 L7.4 0 Z" }
        }
    }

    component Value: PlasmaComponents.Label {
        property int px
        font.pixelSize: px
        font.weight: Font.DemiBold
        font.features: ({ "tnum": 1 })
        Layout.alignment: Qt.AlignVCenter
    }

    compactRepresentation: MouseArea {
        id: compact
        readonly property int base: Math.min(height, Kirigami.Units.iconSizes.medium)
        readonly property int ring: Math.round(base * 0.78)              // anneaux un peu plus petits que les icônes
        readonly property int px: Math.max(10, Math.round(base * 0.6))   // texte des valeurs
        readonly property bool unfolded: !root.collapsed
        Layout.minimumWidth: row.implicitWidth  // pas de marge en plus : le panneau espace déjà les widgets
        Layout.preferredWidth: Layout.minimumWidth
        Layout.maximumWidth: Layout.minimumWidth
        Layout.fillHeight: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        onClicked: mouse => {
            if (mouse.button === Qt.MiddleButton) { root.sourceSuivante(); return }
            root.refresh(true)
            root.ouvrir("claude")
        }
        onDoubleClicked: mouse => {
            if (mouse.button === Qt.MiddleButton) { root.sourceSuivante(); return }
        }

        // Trait « carte ouverte » de Plasma (CompactApplet.qml) : il couvre tout le widget. Ici il s'arrête aux
        // compteurs, sans le capot ni la flèche.
        readonly property Item trait: {
            let p = parent
            while (p && p.objectName !== "org.kde.desktop-CompactApplet") p = p.parent
            return p?.expandedFeedback ?? null
        }
        Binding {
            target: compact.trait?.anchors ?? null
            property: "rightMargin"
            value: compact.width - row.x - mesures.x - mesures.width
            when: compact.trait !== null && compact.unfolded
        }

        // Les watts et la température changent souvent : largeur réservée au plus juste
        // (« 8,8 W » ou « 88 W », « 88 °C »), pour que la barre ne bouge pas à chaque mesure.
        TextMetrics {
            id: mW1
            font.family: Kirigami.Theme.defaultFont.family
            font.pixelSize: compact.px
            font.weight: Font.DemiBold
            font.features: ({ "tnum": 1 })
            text: "8,8 W"
        }
        TextMetrics { id: mW2; font: mW1.font; text: "88 W" }
        TextMetrics { id: mT; font: mW1.font; text: "88 °C" }

        RowLayout {
            id: row
            anchors.centerIn: parent
            // Toute la hauteur de la barre : sinon, replié, la flèche (seul élément visible,
            // sans hauteur propre) aurait une zone de clic de 0 px.
            height: parent.height
            spacing: Kirigami.Settings.tabletMode ? Kirigami.Units.largeSpacing + Kirigami.Units.smallSpacing : Kirigami.Units.largeSpacing

            // Watts et température : leur clic ouvre leur panneau (pas l'actualisation Claude).
            MouseArea {
                visible: compact.unfolded
                Layout.fillHeight: true
                Layout.preferredWidth: wRow.implicitWidth
                onClicked: root.ouvrir("watts")
                Bulle { mainText: "Consommation : " + root.fmtW(root.watts); subText: root.bulleWatts }
                Pastille { de: wRow; visible: root.wattsHauts }
                RowLayout {
                    id: wRow
                    anchors.centerIn: parent
                    spacing: Math.round(Kirigami.Units.smallSpacing / 2)
                    Bolt {
                        Layout.preferredWidth: Math.round(compact.ring * 0.55)
                        Layout.preferredHeight: Math.round(compact.ring * 0.85)
                        color: root.wattsHauts ? "white" : root.eclair
                    }
                    Value {
                        px: compact.px; text: root.fmtW(root.watts)
                        Layout.preferredWidth: Math.ceil(Math.max(mW1.advanceWidth, mW2.advanceWidth))
                        color: root.wattsHauts ? "white" : root.eclair
                    }
                }
            }

            MouseArea {
                visible: compact.unfolded
                Layout.fillHeight: true
                Layout.leftMargin: -Kirigami.Units.smallSpacing  // les watts gardent déjà une réserve à droite
                Layout.preferredWidth: tRow.implicitWidth
                onClicked: root.ouvrir("temps")
                Bulle { mainText: "Processeur : " + temps.fmt(temps.shown); subText: root.bulleTemps }
                Pastille { de: tRow; visible: root.cpuChaud }
                RowLayout {
                    id: tRow
                    anchors.centerIn: parent
                    spacing: Math.round(Kirigami.Units.smallSpacing / 2)
                    Thermo {
                        Layout.preferredWidth: Math.round(compact.ring * 0.5)
                        Layout.preferredHeight: Math.round(compact.ring * 0.9)
                        value: temps.shown
                        color: root.cpuChaud ? "white" : root.thermometre(temps.shown)
                        trackColor: root.cpuChaud ? Qt.alpha("white", 0.45) : root.track
                    }
                    Value {
                        px: compact.px
                        text: temps.fmt(temps.shown)
                        Layout.preferredWidth: Math.max(Math.ceil(mT.advanceWidth), implicitWidth)
                        color: root.cpuChaud ? "white" : root.thermometre(temps.shown)
                    }
                }
            }

            // 5 h et 7 j : leur clic tombe sur le clic général (actualiser l'usage Claude).
            RowLayout {
                id: mesures
                visible: compact.unfolded
                Layout.fillHeight: true
                spacing: row.spacing

                Compteurs {
                    visible: root.voitClaude
                    Layout.fillHeight: true
                    widget: root; nom: "Claude"
                    logo: "../icons/claude.svg"; avecLogo: serre
                    serre: root.sources.length > 1
                    ring: compact.ring; px: compact.px; ecart: row.spacing
                    session: root.session; week: root.week
                    bulleSession: root.bulleSession; bulleSemaine: root.bulleSemaine
                    perime: root.stale && root.vieux
                }
                Compteurs {
                    visible: root.voitGpt
                    Layout.fillHeight: true
                    widget: root; nom: "ChatGPT"
                    logo: "../icons/chatgpt.svg"; avecLogo: true
                    serre: root.sources.length > 1
                    ring: compact.ring; px: compact.px; ecart: row.spacing
                    session: gpt.session; week: gpt.week
                    bulleSession: root.bulleGpt(gpt.sessionReset ? "Réinitialisée à " + root.hour(gpt.sessionReset) : "")
                    bulleSemaine: root.bulleGpt(gpt.weekReset ? "Réinitialisée " + root.day(gpt.weekReset) : "")
                    perime: !gpt.ok
                }
                Compteurs {
                    visible: root.voitAnti
                    Layout.fillHeight: true
                    widget: root; nom: "Antigravity"
                    logo: "../icons/antigravity.svg"; avecLogo: true
                    serre: true; unSeul: true
                    ring: compact.ring; px: compact.px; ecart: row.spacing
                    week: anti.principal && anti.principal.vide ? 100 : -1
                    mot: !anti.principal ? "?" : anti.principal.vide ? "" : "OK"
                    bulleSemaine: root.bulleAnti
                    perime: !anti.ok
                }
            }

            // Capot fermé = écran éteint seulement. Allumé : pastille pleine.
            MouseArea {
                visible: compact.unfolded
                Layout.fillHeight: true
                Layout.preferredWidth: compact.ring
                onClicked: root.basculerCapot()
                Bulle {
                    mainText: "Capot fermé : " + (root.capotEcran ? "écran éteint seulement" : "mise en veille")
                    subText: root.bulleCapot
                }
                Rectangle {
                    anchors.centerIn: parent
                    visible: root.capotEcran
                    width: compact.ring
                    height: width
                    radius: Math.round(width * 0.24)
                    color: root.track
                }
                Teinte {
                    anchors.centerIn: parent
                    width: root.capotEcran ? Math.round(compact.ring * 0.78) : Kirigami.Units.iconSizes.smallMedium
                    height: width
                    color: root.dessin
                    source: "../icons/portable-barre-blanc.svg"
                    opacity: root.capotOccupe ? 0.5 : 1
                }
            }

            // Flèche au bord droit : elle ne bouge pas quand les valeurs se replient,
            // donc un 2e clic au même endroit les ré-affiche. ‹ = afficher, › = cacher.
            MouseArea {
                Layout.fillHeight: true
                Layout.preferredWidth: Kirigami.Settings.tabletMode ? Kirigami.Units.iconSizes.small : 10
                onClicked: root.toggleCollapsed()
                Bulle { mainText: "Usage Claude"; subText: root.bulleFleche }
                Kirigami.Icon {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.small
                    height: width
                    source: root.collapsed ? "arrow-left" : "arrow-right"
                }
            }
        }
    }

    // l'alerte : l'icône et le chiffre, sans la réserve de largeur à droite du chiffre
    component Pastille: Rectangle {
        property Item de
        readonly property Item chiffre: de.children[1]
        x: de.x - 3
        anchors.verticalCenter: parent.verticalCenter
        width: chiffre.x + chiffre.implicitWidth + 6
        height: Math.min(parent.height, 18)
        radius: 5
        color: root.fondAlerte
    }

    component Bulle: PlasmaCore.ToolTipArea {
        anchors.fill: parent
        textFormat: Text.PlainText
        onAboutToShow: root.bulleVue = Date.now()
    }

    // ───────────── Tableau de bord des températures ─────────────
    component Num: PlasmaComponents.Label {
        font.weight: Font.DemiBold
        font.features: ({ "tnum": 1 })
        horizontalAlignment: Text.AlignRight
    }

    component Reading: RowLayout {
        id: rd
        property var sensor
        readonly property real v: temps.values[sensor.path] !== undefined ? temps.values[sensor.path] : -1
        spacing: Kirigami.Units.smallSpacing
        Layout.fillWidth: true
        Layout.preferredWidth: 1                 // colonnes de même largeur
        PlasmaComponents.Label { text: rd.sensor.label; Layout.fillWidth: true; elide: Text.ElideRight }
        Num { text: temps.fmt(rd.v); color: root.chaleur(rd.v, rd.sensor.warn, rd.sensor.hot) }
    }

    component Section: ColumnLayout {
        id: sec
        property string title
        property var items: []
        property int columns: 2
        property string note
        visible: sec.items.length > 0
        spacing: Kirigami.Units.smallSpacing
        Layout.fillWidth: true
        Kirigami.Heading { level: 5; text: sec.title }
        GridLayout {
            columns: sec.columns
            columnSpacing: Kirigami.Units.gridUnit
            rowSpacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true
            Repeater { model: sec.items; Reading { required property var modelData; sensor: modelData } }
        }
        PlasmaComponents.Label {
            visible: sec.note !== ""
            text: sec.note
            opacity: root.secondary
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }

    component Ligne: RowLayout {
        id: lg
        property string label
        property string valeur
        spacing: Kirigami.Units.smallSpacing
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        PlasmaComponents.Label { text: lg.label; Layout.fillWidth: true; elide: Text.ElideRight }
        Num { text: lg.valeur }
    }

    fullRepresentation: Item {
        readonly property int m: Kirigami.Units.largeSpacing
        Layout.minimumWidth: Kirigami.Units.gridUnit * 20
        Layout.preferredWidth: Layout.minimumWidth
        Layout.minimumHeight: (root.panneau === "watts" ? colW : root.panneau === "claude" ? colC : col).implicitHeight + 2 * m
        Layout.preferredHeight: Layout.minimumHeight
        Layout.maximumHeight: Layout.minimumHeight

        ColumnLayout {
            id: colW
            visible: root.panneau === "watts"
            anchors.fill: parent
            anchors.margins: parent.m
            spacing: Kirigami.Units.largeSpacing

            RowLayout {
                spacing: Kirigami.Units.largeSpacing
                Layout.fillWidth: true
                Bolt {
                    Layout.preferredWidth: Math.round(Kirigami.Units.gridUnit * 1.25)
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                    color: root.eclair
                }
                Num {
                    text: root.fmtW(root.watts)
                    font.pixelSize: Kirigami.Units.gridUnit * 2
                    color: root.eclair
                }
                ColumnLayout {
                    spacing: 0
                    Layout.fillWidth: true
                    Kirigami.Heading { level: 4; text: root.powerSource === "battery" ? "Batterie (conso totale)" : root.powerSource === "fige" ? root.pasMesurable : "Toute la machine" }
                    PlasmaComponents.Label {
                        text: root.wattsPeak >= 0 ? "Pic : " + root.fmtW(root.wattsPeak) + " à " + temps.hour(root.wattsPeakAt) : ""
                        opacity: root.secondary
                    }
                }
            }

            ColumnLayout {
                visible: root.parts.length > 0
                spacing: Kirigami.Units.smallSpacing
                Layout.fillWidth: true
                Kirigami.Heading { level: 5; text: "Où partent les watts" }
                GridLayout {
                    columns: 2
                    columnSpacing: Kirigami.Units.gridUnit
                    rowSpacing: Kirigami.Units.smallSpacing
                    Layout.fillWidth: true
                    Repeater {
                        model: root.parts
                        Ligne { required property var modelData; label: modelData.label; valeur: root.fmtPart(modelData.w) }
                    }
                }
                PlasmaComponents.Label {
                    visible: !root.puceDetaillee
                    text: "Détail de la puce : lancer une fois « pkexec sh ~/.local/src/glime-demons/installer-rapl-detail.sh »."
                    opacity: root.secondary
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            ColumnLayout {
                visible: !!root.detail && root.detail.applis.length > 0
                spacing: Kirigami.Units.smallSpacing
                Layout.fillWidth: true
                Kirigami.Heading { level: 5; text: "Ce qui consomme le plus" }
                GridLayout {
                    columns: 4
                    columnSpacing: Kirigami.Units.gridUnit
                    rowSpacing: Kirigami.Units.smallSpacing
                    Layout.fillWidth: true
                    PlasmaComponents.Label { text: "Appli"; opacity: root.secondary; font: Kirigami.Theme.smallFont; Layout.fillWidth: true }
                    PlasmaComponents.Label { text: "Processeur"; opacity: root.secondary; font: Kirigami.Theme.smallFont; Layout.alignment: Qt.AlignRight }
                    PlasmaComponents.Label { text: "Graphique"; opacity: root.secondary; font: Kirigami.Theme.smallFont; Layout.alignment: Qt.AlignRight }
                    PlasmaComponents.Label { text: "Watts"; opacity: root.secondary; font: Kirigami.Theme.smallFont; Layout.alignment: Qt.AlignRight }
                    Repeater {
                        model: root.cellules
                        delegate: PlasmaComponents.Label {
                            required property var modelData
                            text: modelData.t
                            font.weight: modelData.nom ? Font.Normal : Font.DemiBold
                            font.features: ({ "tnum": 1 })
                            horizontalAlignment: modelData.nom ? Text.AlignLeft : Text.AlignRight
                            elide: Text.ElideRight
                            Layout.fillWidth: modelData.nom
                            Layout.alignment: modelData.nom ? Qt.AlignLeft : Qt.AlignRight
                        }
                    }
                }
                PlasmaComponents.Label {
                    text: root.detail && root.detail.puce_figee ? "Compteurs de la puce figés : watts pas mesurables en ce moment."
                        : "Watts estimés : part du temps processeur × watts "
                        + (root.puceDetaillee ? "des cœurs, part du temps graphique × watts de la partie graphique." : "de la puce.")
                    opacity: root.secondary
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            PlasmaComponents.Label {
                visible: text !== ""
                text: root.batterieTexte
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
            }

            PlasmaComponents.Label {
                text: root.detailAt ? "Actualisé à " + temps.hour(root.detailAt, true) + " · toutes les 2 s" : "Mesure en cours…"
                opacity: root.secondary
                font: Kirigami.Theme.smallFont
                Layout.alignment: Qt.AlignRight
            }
        }

        ColumnLayout {
            id: col
            visible: root.panneau === "temps"
            anchors.fill: parent
            anchors.margins: parent.m
            spacing: Kirigami.Units.largeSpacing

            // Processeur : grand chiffre + pic
            RowLayout {
                spacing: Kirigami.Units.largeSpacing
                Layout.fillWidth: true
                Thermo {
                    Layout.preferredWidth: Math.round(Kirigami.Units.gridUnit * 1.1)
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                    value: temps.cpu
                    color: root.thermometre(temps.cpu)
                    trackColor: root.track
                }
                Num {
                    text: temps.fmt(temps.cpu)
                    font.pixelSize: Kirigami.Units.gridUnit * 2
                    color: root.thermometre(temps.cpu)
                }
                ColumnLayout {
                    spacing: 0
                    Layout.fillWidth: true
                    Kirigami.Heading { level: 4; text: "Processeur" }
                    PlasmaComponents.Label {
                        text: temps.peak >= 0 ? "Pic : " + temps.fmt(temps.peak) + " à " + temps.hour(temps.peakAt) : ""
                        opacity: root.secondary
                    }
                }
            }

            // Courbe des 2 dernières minutes (calculée seulement tableau ouvert)
            ColumnLayout {
                spacing: Kirigami.Units.smallSpacing
                Layout.fillWidth: true
                Item {
                    id: spark
                    Layout.fillWidth: true
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                    readonly property var h: root.expanded ? temps.history : []
                    readonly property real lo: h.length ? Math.min(...h) : 0
                    readonly property real hi: h.length ? Math.max(...h) : 0
                    readonly property real span: Math.max(10, hi - lo)
                    readonly property real base: (hi + lo) / 2 - span / 2
                    readonly property real step: width / (temps.historyLen - 1)
                    readonly property var pts: {
                        const p = []
                        for (let i = 0; i < h.length; i++)
                            p.push(Qt.point(width - (h.length - 1 - i) * step,
                                            2 + (1 - (h[i] - base) / span) * (height - 4)))
                        return p
                    }
                    Shape {
                        anchors.fill: parent
                        visible: spark.pts.length > 1
                        preferredRendererType: Shape.CurveRenderer
                        ShapePath {
                            strokeColor: "transparent"
                            fillColor: Qt.rgba(Kirigami.Theme.highlightColor.r, Kirigami.Theme.highlightColor.g, Kirigami.Theme.highlightColor.b, 0.18)
                            PathPolyline {
                                path: spark.pts.length > 1
                                    ? [Qt.point(spark.pts[0].x, spark.height)].concat(spark.pts, [Qt.point(spark.width, spark.height)])
                                    : []
                            }
                        }
                        ShapePath {
                            strokeColor: Kirigami.Theme.highlightColor
                            strokeWidth: 2
                            fillColor: "transparent"
                            joinStyle: ShapePath.RoundJoin
                            capStyle: ShapePath.RoundCap
                            PathPolyline { path: spark.pts }
                        }
                    }
                    Rectangle {
                        anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
                        height: 1
                        color: root.track
                    }
                }
                PlasmaComponents.Label {
                    text: spark.h.length > 1
                        ? "2 dernières minutes : de " + Math.round(spark.lo) + " à " + temps.fmt(spark.hi)
                        : "Courbe des 2 dernières minutes : en cours…"
                    opacity: root.secondary
                    font: Kirigami.Theme.smallFont
                }
            }

            Section {
                title: "Cœurs (P = performants, E = économes)"
                items: temps.group("core")
                columns: 4
            }
            Section { title: "Carte mère"; items: temps.group("board") }
            Section {
                title: "Stockage et réseau"
                items: temps.group("disk").concat(temps.group("other"))
                note: temps.diskPaths.length ? "Le SSD est lu toutes les 10 s seulement : chaque lecture le réveille." : ""
            }

            PlasmaComponents.Label {
                text: temps.updated ? "Actualisé à " + temps.hour(temps.updated, true) + " · toutes les 2 s" : ""
                opacity: root.secondary
                font: Kirigami.Theme.smallFont
                Layout.alignment: Qt.AlignRight
            }
        }

        ColumnLayout {
            id: colC
            visible: root.panneau === "claude"
            anchors.fill: parent
            anchors.margins: parent.m
            spacing: Kirigami.Units.smallSpacing
            readonly property var p: root.projets
            readonly property var liste: p ? p.projets.filter(x => x.points > 0) : []
            readonly property real total: liste.reduce((s, x) => s + x.points, 0)
            readonly property real plus: liste.length ? liste[0].points : 1
            readonly property var tete: liste.slice(0, 6)
            readonly property real reste: liste.slice(6).reduce((s, x) => s + x.points, 0)
            readonly property var jours: p ? Object.keys(p.jours).sort().slice(-7) : []
            readonly property real jourMax: jours.reduce((m, j) => Math.max(m, p.jours[j]), 0.1)
            function part(x) { return total > 0 ? Math.round(100 * x / total) + " %" : "" }
            function pile(j) {
                const t = p.projets.filter(x => x.jours[j] > 0).sort((a, b) => b.jours[j] - a.jours[j])
                const r = t.slice(0, 4).map(x => ({ v: x.jours[j], rgb: x.rgb }))
                const autres = t.slice(4).reduce((s, x) => s + x.jours[j], 0)
                if (autres > 0) r.push({ v: autres, rgb: "58,58,68" })
                return r.reverse()
            }

            RowLayout {
                Layout.fillWidth: true
                PlasmaComponents.Label { text: "Dans la barre"; opacity: root.secondary; Layout.fillWidth: true }
                Repeater {
                    model: [{ t: "Claude", s: "claude" }, { t: "ChatGPT", s: "chatgpt" }, { t: "Antigravity", s: "antigravity" }]
                    PlasmaComponents.ToolButton {
                        required property var modelData
                        text: modelData.t
                        down: root.sources.includes(modelData.s)
                        onClicked: root.basculerSource(modelData.s)
                    }
                }
            }
            Quotas {
                texte: root.texte
                discret: root.discret
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                comptes: [{ nom: "Claude", quotas: [
                              { t: "semaine", v: root.pct(root.week), r: root.weekReset ? root.jour(root.weekReset) : "", e: root.est ? root.est.w : null },
                              { t: "5 h", v: root.pct(root.session), r: root.sessionReset ? root.hour(root.sessionReset) : "" }] },
                          { nom: "ChatGPT", quotas: [
                              { t: "semaine", v: root.pct(gpt.week), r: gpt.weekReset ? root.jour(gpt.weekReset) : "" },
                              { t: "5 h", v: root.pct(gpt.session), r: gpt.sessionReset ? root.hour(gpt.sessionReset) : "" }] },
                          { nom: "Antigravity",
                            quotas: anti.principal ? [{ t: anti.principal.nom, v: anti.principal.vide ? "Vide" : "OK", vide: anti.principal.vide,
                                                        r: anti.principal.vide ? root.jour(anti.principal.retour) : "" }] : [],
                            note: anti.groupes.slice(1).filter(g => g.vide).map(root.motAnti)
                                .concat(anti.raison ? "Pas lisible : " + anti.raison : root.sansPourcent).join("\n") }]
            }
            Kirigami.Heading { level: 4; text: "Claude : où part ta semaine"; font.weight: Font.Bold; Layout.topMargin: Kirigami.Units.gridUnit * 0.8 }
            PlasmaComponents.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                color: root.discret
                font: Kirigami.Theme.smallFont
                text: !colC.p ? "Calcul…" : "Depuis " + root.day(colC.p.semaine.debut) + " · 1 point = 1 % de ta semaine"
            }
            Kirigami.Heading { level: 5; text: "Par projet"; Layout.topMargin: Kirigami.Units.smallSpacing }
            Repeater {
                model: colC.tete
                RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    Rectangle { Layout.preferredWidth: 9; Layout.preferredHeight: 9; radius: 4.5; color: root.teinte(modelData.rgb) }
                    PlasmaComponents.Label { text: modelData.titre; elide: Text.ElideRight; Layout.fillWidth: true; Layout.preferredWidth: 1 }
                    Rectangle {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 5
                        Layout.preferredHeight: 8
                        radius: 4
                        color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.1)
                        Rectangle { width: parent.width * modelData.points / colC.plus; height: parent.height; radius: 4; color: root.teinte(modelData.rgb) }
                    }
                    Num { text: root.fr1(modelData.points) + " pt"; Layout.preferredWidth: Kirigami.Units.gridUnit * 2.6; horizontalAlignment: Text.AlignRight }
                    PlasmaComponents.Label {
                        text: colC.part(modelData.points)
                        opacity: root.secondary
                        font: Kirigami.Theme.smallFont
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 1.8
                        horizontalAlignment: Text.AlignRight
                    }
                }
            }
            RowLayout {
                visible: colC.reste > 0
                Layout.fillWidth: true
                PlasmaComponents.Label { text: (colC.liste.length - colC.tete.length) + " autres"; opacity: root.secondary; Layout.fillWidth: true }
                Num { text: root.fr1(colC.reste) + " pt" }
                PlasmaComponents.Label { text: colC.part(colC.reste); opacity: root.secondary; font: Kirigami.Theme.smallFont; Layout.preferredWidth: Kirigami.Units.gridUnit * 1.8; horizontalAlignment: Text.AlignRight }
            }

            Kirigami.Heading { level: 5; text: "Par jour"; Layout.topMargin: Kirigami.Units.smallSpacing; visible: colC.jours.length > 0 }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                Repeater {
                    model: colC.jours
                    ColumnLayout {
                        required property string modelData
                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        spacing: 2
                        PlasmaComponents.Label { text: root.fr1(colC.p.jours[modelData]); font: Kirigami.Theme.smallFont; Layout.alignment: Qt.AlignHCenter }
                        Item {
                            Layout.fillWidth: true
                            Layout.preferredHeight: Kirigami.Units.gridUnit * 4
                            Column {
                                anchors.bottom: parent.bottom
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: Math.min(parent.width, Kirigami.Units.gridUnit * 1.6)
                                spacing: 2
                                Repeater {
                                    model: colC.pile(modelData)
                                    Rectangle {
                                        required property var modelData
                                        width: parent.width
                                        height: Math.max(2, Kirigami.Units.gridUnit * 4 * modelData.v / colC.jourMax - 2)
                                        radius: 2
                                        color: root.teinte(modelData.rgb)
                                    }
                                }
                            }
                        }
                        PlasmaComponents.Label {
                            text: new Date(modelData + "T12:00").toLocaleString(Qt.locale(), "ddd d")
                            opacity: root.secondary
                            font: Kirigami.Theme.smallFont
                            Layout.alignment: Qt.AlignHCenter
                        }
                    }
                }
            }
            PlasmaComponents.Label {
                text: "Clic du milieu sur les anneaux : un seul compte, ou tous."
                Layout.topMargin: Kirigami.Units.largeSpacing
                color: root.discret
                font: Kirigami.Theme.smallFont
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
            }
        }
    }

    P5Support.DataSource {
        id: projetsSrc
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            try { root.projets = JSON.parse(data["stdout"]) } catch (e) {}
        }
    }

    P5Support.DataSource {
        id: exec
        engine: "executable"
        connectedSources: []
        onNewData: (source, data) => {
            disconnectSource(source)
            root.handle(data["stdout"], source.endsWith("--cache"))
        }
    }

    // Mode de secours pour les watts si la lecture directe est interdite :
    // un simple « cat » (sans shell) toutes les 2 s, soit ~1,5 ms de CPU. Rien si replié.
    P5Support.DataSource {
        engine: "executable"
        interval: 2000
        connectedSources: root.xhrOk || root.collapsed ? [] : [root.powerCmd]
        onNewData: (source, data) => {
            const out = data["stdout"] || ""
            const c = out.split("\n").filter(l => /^\d+$/.test(l))
            if (!root.onPsys(Date.now(), c.length === 2 ? c[0] : "", c[1])) root.onBattery(out)
        }
    }

    P5Support.DataSource {
        id: releve
        engine: "executable"
        onNewData: source => disconnectSource(source)
    }

    // Détail des watts : un lancement de watts-detail toutes les 2 s, panneau watts ouvert seulement.
    P5Support.DataSource {
        engine: "executable"
        interval: 2000
        connectedSources: root.expanded && root.panneau === "watts" ? [root.detailCmd] : []
        onNewData: (source, data) => {
            try { root.detail = JSON.parse(data["stdout"]); root.detailAt = Date.now() } catch (e) {}
        }
    }

    // Après une mise en veille, le moteur « time » signale le saut d'horloge :
    // on actualise tout de suite. Fuseau que rien d'autre n'utilise + intervalle 0
    // = jamais de réveil périodique.
    P5Support.DataSource {
        engine: "time"
        connectedSources: ["Pacific/Kiritimati"]
        interval: 0
        onNewData: if (Date.now() - root.lastRun > 120000) root.refresh()
    }

    P5Support.DataSource {
        id: capot
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            root.capotEcran = (data["stdout"] || "").trim().endsWith("1")
            root.capotOccupe = false
        }
    }

    Timer { id: poll; interval: root.pollMs; repeat: true; running: true; onTriggered: root.refresh() }
    Timer { id: resetTimer; repeat: false; onTriggered: root.refresh() }
    Timer { id: retry; repeat: false; onTriggered: root.refresh() }
    // Watts : 1 lecture toutes les 3 s en lecture directe, rien si replié ;
    // sinon c'est le mode « cat » ci-dessus.
    Timer { interval: 3000; repeat: true; running: root.xhrOk && !root.collapsed; triggeredOnStart: true; onTriggered: { root.sample(); root.guetter() } }

    Component.onCompleted: { exec.connectSource(cmd + " --cache"); refresh(); horlogeTimer.start(); capot.connectSource(capotCmd + " etat") }
}
