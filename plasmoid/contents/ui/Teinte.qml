// Image d'une seule couleur, peinte à la couleur voulue. Kirigami.Icon { isMask } n'agit pas sur un fichier.
import QtQuick
import QtQuick.Effects

Item {
    id: teinte
    property alias source: image.source
    property color color
    Image {
        id: image
        anchors.fill: parent
        visible: false
        sourceSize: Qt.size(96, 96)
        mipmap: true
        fillMode: Image.PreserveAspectFit
    }
    MultiEffect {
        anchors.fill: parent
        source: image
        // les images sont en gris très clair (#e5e7eb) : ramenées au blanc, elles prennent la couleur exacte
        brightness: 0.1
        colorization: 1
        colorizationColor: teinte.color
    }
}
