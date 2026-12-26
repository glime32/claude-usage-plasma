// Racine de Widget.qml : ce que la coquille lui prend, avec les noms et les valeurs de départ de PlasmoidItem.
import QtQuick
import org.kde.plasma.plasmoid

Item {
    property Component compactRepresentation
    property Component fullRepresentation
    property Component preferredRepresentation
    // seulement pour une carte à titre dans la zone de notification
    property Component titreCarte
    property bool expanded: false
    property string toolTipMainText: Plasmoid.title
    property string toolTipSubText: Plasmoid.metaData.description
    property int toolTipTextFormat: Text.AutoText
    property Item toolTipItem: null
    property int switchWidth: -1
    property int switchHeight: -1
    property bool hideOnWindowDeactivate: true

    // pour un objet qui doit survivre au changement de version (il ne garde pas ses liaisons, seulement ses valeurs)
    function garder(nom, composant) {
        const memoire = parent.memoire; // celle de la coquille
        if (!memoire[nom])
            memoire[nom] = composant.createObject(parent);
        return memoire[nom];
    }

    anchors.fill: parent
}
