// La zone de notification range le titre d'une carte dans le sien, mais seulement si la carte est de ce type.
// Le widget donne donc son titre à part (titreCarte).
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.extras as PlasmaExtras

PlasmaExtras.Representation {
    property Component titre
    property alias vue: carte.sourceComponent
    readonly property Item dedans: carte.item

    collapseMarginsHint: true
    Layout.minimumWidth: dedans ? dedans.Layout.minimumWidth : 0
    Layout.minimumHeight: dedans ? dedans.Layout.minimumHeight : 0
    Layout.preferredWidth: dedans ? dedans.Layout.preferredWidth : -1
    Layout.preferredHeight: dedans ? dedans.Layout.preferredHeight : -1
    Layout.maximumWidth: dedans ? dedans.Layout.maximumWidth : Infinity
    Layout.maximumHeight: dedans ? dedans.Layout.maximumHeight : Infinity

    header: PlasmaExtras.PlasmoidHeading {
        Loader {
            anchors.fill: parent
            sourceComponent: titre
        }
    }
    contentItem: Loader {
        id: carte
        focus: true
    }
}
