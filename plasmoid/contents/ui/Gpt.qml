// Quotas ChatGPT/Codex, lus par tools/usage-codex.sh seulement s'ils sont affichés.
import QtQuick
import org.kde.plasma.plasma5support as P5Support

Item {
    id: gpt
    property int session: -1
    property int week: -1
    property real sessionReset: 0
    property real weekReset: 0
    property real updated: 0
    property bool ok: true
    property bool actif: false
    readonly property string cmd: 'bash "$HOME/.local/share/plasma/plasmoids/org.glime.claudeusage/tools/usage-codex.sh"'

    function charger(option) { src.connectSource(cmd + (option ? " " + option : "")) }
    onActifChanged: if (actif) charger()

    P5Support.DataSource {
        id: src
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            let d = {}
            try { d = JSON.parse(data["stdout"]) } catch (e) {}
            if (source.endsWith("--cache") && !d.ok) return
            gpt.ok = !!d.ok
            if (d.w === undefined) return
            gpt.session = d.s ?? -1
            gpt.week = d.w
            gpt.sessionReset = d.sr || 0
            gpt.weekReset = d.wr || 0
            gpt.updated = d.t
        }
    }

    Timer { interval: 300000; repeat: true; running: gpt.actif; onTriggered: gpt.charger() }
    Component.onCompleted: charger("--cache")
}
