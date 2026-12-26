// Quotas de Claude, ChatGPT et Antigravity, un cadre chacun, en haut du panneau « où part ta semaine ».
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: quotas
    property var comptes: []
    property color texte
    property color discret
    // e : l'estimation de claude-usage, { k: état, t: instant }. Rien d'écrit si la semaine tient jusqu'à sa
    // remise à zéro. L'heure seulement à moins de 48 h : avant, elle bouge de plusieurs heures.
    function pleine(e) {
        const reste = e && e.k === "atteinte" ? e.t - Date.now() / 1000 : 0
        return reste <= 0 ? "" : "Pleine " + new Date((e.t + 1800) * 1000).toLocaleString(Qt.locale(), reste < 48 * 3600 ? "ddd h 'h'" : "dddd")
    }
    spacing: Kirigami.Units.largeSpacing

    Repeater {
        model: quotas.comptes
        Rectangle {
            id: compte
            required property var modelData
            color: Qt.alpha(Kirigami.Theme.highlightColor, 0.05)
            border.color: Qt.alpha(Kirigami.Theme.highlightColor, 0.25)
            radius: 8
            Layout.fillWidth: true
            implicitHeight: contenu.implicitHeight + 2 * Kirigami.Units.largeSpacing
            ColumnLayout {
                id: contenu
                anchors.fill: parent
                anchors.margins: Kirigami.Units.largeSpacing
                anchors.leftMargin: Kirigami.Units.largeSpacing * 1.5
                spacing: 0
                PlasmaComponents.Label {
                    text: compte.modelData.nom
                    color: quotas.texte
                    font.pixelSize: Math.round(Kirigami.Units.gridUnit * 1.05)
                    font.weight: Font.Bold
                }
                RowLayout {
                    visible: compte.modelData.quotas.length > 0
                    spacing: Kirigami.Units.largeSpacing
                    Layout.fillWidth: true
                    Repeater {
                        model: compte.modelData.quotas
                        ColumnLayout {
                            id: quota
                            required property var modelData
                            required property int index
                            spacing: 0
                            Layout.alignment: Qt.AlignTop
                            Layout.fillWidth: index > 0
                            Layout.preferredWidth: index ? 1 : Kirigami.Units.gridUnit * 9.75
                            RowLayout {
                                spacing: Kirigami.Units.smallSpacing * 1.5
                                PlasmaComponents.Label {
                                    text: quota.modelData.v
                                    color: quotas.texte
                                    font.pixelSize: Kirigami.Units.gridUnit * 2
                                    font.weight: Font.DemiBold
                                    font.features: ({ "tnum": 1 })
                                    Layout.alignment: Qt.AlignBaseline
                                }
                                PlasmaComponents.Label { text: quota.modelData.t; color: quotas.texte; Layout.alignment: Qt.AlignBaseline }
                            }
                            PlasmaComponents.Label {
                                visible: text !== ""
                                text: quota.modelData.r ? (quota.modelData.vide ? "Retour : " : "Remise à zéro : ") + quota.modelData.r : ""
                                color: quotas.discret
                                font: Kirigami.Theme.smallFont
                            }
                            PlasmaComponents.Label {
                                visible: text !== ""
                                text: quotas.pleine(quota.modelData.e)
                                color: quotas.texte
                                font: Kirigami.Theme.smallFont
                                wrapMode: Text.WordWrap
                                Layout.fillWidth: true
                            }
                        }
                    }
                }
                PlasmaComponents.Label {
                    visible: text !== ""
                    text: compte.modelData.note || ""
                    color: quotas.discret
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
        }
    }
}
