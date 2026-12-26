// Quota d'Antigravity : vide ou pas, par groupe de modèles, lu par tools/usage-antigravity.sh.
import QtQuick
import org.kde.plasma.plasma5support as P5Support

Item {
    id: anti
    property var groupes: []
    property bool ok: false
    property bool actif: false
    property string raison
    readonly property var principal: groupes.length ? groupes[0] : null
    readonly property string cmd: 'bash "$HOME/.local/share/plasma/plasmoids/org.glime.claudeusage/tools/usage-antigravity.sh"'

    function charger() { src.connectSource(cmd) }

    P5Support.DataSource {
        id: src
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            let d = {}
            try { d = JSON.parse(data["stdout"]) } catch (e) {}
            anti.raison = d.ok ? "" : d.ok === false ? "aucune réponse d'Antigravity depuis 8 jours" : "le relevé a échoué"
            anti.ok = !!d.ok
            if (d.ok !== undefined) anti.groupes = d.groupes || []
        }
    }

    Timer { interval: 300000; repeat: true; running: anti.actif; onTriggered: anti.charger() }
    Component.onCompleted: charger()
}
