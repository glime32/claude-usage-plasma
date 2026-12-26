// Coquille des widgets maison. Le vrai widget est dans Widget.qml ; « poser-widget » lui en fait charger une
// autre version sans relancer la barre. Ce fichier, les deux Cadre et Guet.qml ne changent qu'avec une relance.
import QtQuick
import org.kde.plasma.plasmoid

PlasmoidItem {
    id: mince

    property Item contenu: null
    // reste d'une version à la suivante : voir « garder » dans Contenu.qml
    readonly property var memoire: ({})
    // faux : pas de dessin à lui dans la barre, Plasma y met l'icône du widget
    readonly property bool dessineBarre: true

    function charger(adresse, fini) {
        const c = Qt.createComponent(adresse, contenu ? Component.Asynchronous : Component.PreferSynchronous, mince);
        if (c.status === Component.Loading)
            c.statusChanged.connect(() => remplacer(c, fini));
        else
            remplacer(c, fini);
    }

    function remplacer(c, fini) {
        if (c.status === Component.Loading)
            return;
        const neuf = c.status === Component.Ready ? c.createObject(mince, { expanded: mince.expanded }) : null;
        const erreur = neuf ? "" : c.errorString() || "création impossible";
        if (neuf) {
            const vieux = contenu;
            contenu = neuf;
            if (vieux)
                vieux.destroy();
        }
        c.destroy();
        fini(erreur);
    }

    compactRepresentation: dessineBarre ? barre : null
    fullRepresentation: Cadre { vue: mince.contenu ? mince.contenu.fullRepresentation : null }
    preferredRepresentation: {
        const voulue = contenu ? contenu.preferredRepresentation : null;
        if (!voulue)
            return null;
        return voulue === contenu.fullRepresentation ? fullRepresentation : compactRepresentation;
    }
    Component {
        id: barre
        Cadre { vue: mince.contenu ? mince.contenu.compactRepresentation : null }
    }

    toolTipMainText: contenu ? contenu.toolTipMainText : ""
    toolTipSubText: contenu ? contenu.toolTipSubText : ""
    toolTipTextFormat: contenu ? contenu.toolTipTextFormat : Text.PlainText
    toolTipItem: contenu ? contenu.toolTipItem : null
    switchWidth: contenu ? contenu.switchWidth : -1
    switchHeight: contenu ? contenu.switchHeight : -1
    hideOnWindowDeactivate: contenu ? contenu.hideOnWindowDeactivate : true

    onExpandedChanged: ouvert => {
        if (contenu)
            contenu.expanded = ouvert;
    }
    Connections {
        target: mince.contenu
        function onExpandedChanged() { mince.expanded = mince.contenu.expanded; }
    }

    // à part : si ce module de Plasma disparaît un jour, le widget marche encore
    Loader {
        source: "Guet.qml"
        onLoaded: item.mince = mince
    }

    Component.onCompleted: charger(Qt.resolvedUrl("Widget.qml"), erreur => {
        if (erreur)
            console.warn(Plasmoid.pluginName, erreur);
    })
}
