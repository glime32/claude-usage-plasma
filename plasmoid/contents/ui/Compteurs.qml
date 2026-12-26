// Les deux anneaux (5 h et semaine) d'un compte dans la barre ; un seul pour Antigravity.
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import org.kde.plasma.components as PlasmaComponents
import org.kde.plasma.core as PlasmaCore
import org.kde.kirigami as Kirigami

RowLayout {
    id: compteurs
    required property var widget      // le PlasmoidItem : couleurs et textes
    property string nom
    property url logo
    property bool avecLogo: false
    property bool unSeul: false
    property bool serre: false        // plusieurs comptes dans la barre : toujours la petite forme
    property int session: -1
    property int week: -1
    property string bulleSession
    property string bulleSemaine
    property bool perime: false
    property string mot               // sans chiffre connu : ce mot à la place de l'anneau
    property int ring
    property int px
    property real ecart

    // Usage bas, ou quota plein à 100 % : deux petits anneaux serrés, sans texte à côté.
    readonly property bool plein: session >= 100 || week >= 100
    readonly property bool bas: serre || (session < 70 && week < 80) || plein

    spacing: bas ? Math.round(Kirigami.Units.smallSpacing / 2) : ecart

    Teinte {
        visible: compteurs.avecLogo
        source: compteurs.logo
        color: compteurs.widget.dessin
        opacity: compteurs.perime ? 0.55 : 1
        Layout.preferredWidth: Math.round(compteurs.ring * 0.72)
        Layout.preferredHeight: Layout.preferredWidth
        Layout.rightMargin: Math.round(Kirigami.Units.smallSpacing / 2)
    }
    Compteur { visible: !compteurs.unSeul; valeur: compteurs.session; etiquette: "5h"; titre: "Session (5 h)"; detail: compteurs.bulleSession }
    Compteur { valeur: compteurs.week; etiquette: "7j"; titre: compteurs.unSeul ? "" : "Semaine"; detail: compteurs.bulleSemaine }

    component Compteur: Item {
        id: c
        property int valeur
        property string etiquette
        property string titre
        property string detail
        readonly property bool cent: valeur >= 100
        Layout.fillHeight: true
        Layout.preferredWidth: ligne.implicitWidth

        PlasmaCore.ToolTipArea {
            anchors.fill: parent
            textFormat: Text.PlainText
            mainText: compteurs.nom + (c.titre ? ", " + c.titre.toLowerCase() + " : " + compteurs.widget.pct(c.valeur) : c.cent ? " : quota vide" : "")
            subText: c.detail
            onAboutToShow: compteurs.widget.bulleVue = Date.now()
        }
        RowLayout {
            id: ligne
            anchors.centerIn: parent
            spacing: Kirigami.Units.smallSpacing
            opacity: compteurs.perime ? 0.55 : 1
            Ring {
                visible: !compteurs.mot
                Layout.preferredWidth: Math.round(compteurs.ring * (c.cent ? 0.8 : 1))
                Layout.preferredHeight: Layout.preferredWidth
                value: c.valeur
                label: c.cent ? "100" : compteurs.bas ? compteurs.widget.nombre(c.valeur) : c.etiquette
                taille: c.cent ? 0.34 : compteurs.bas ? 0.48 : 0.4
                color: c.cent || compteurs.plein ? compteurs.widget.dessin : compteurs.widget.level(c.valeur)
                trackColor: compteurs.widget.track
                labelColor: compteurs.widget.texte
                epais: c.etiquette === "7j"
            }
            PlasmaComponents.Label {
                visible: !compteurs.bas || compteurs.mot !== ""
                text: compteurs.mot || compteurs.widget.pct(c.valeur)
                color: compteurs.mot ? compteurs.widget.dessin : c.valeur < 0 ? compteurs.widget.dim : compteurs.widget.texte
                font.pixelSize: compteurs.px
                font.weight: Font.DemiBold
                font.features: ({ "tnum": 1 })
            }
        }
    }

    // Anneau dessiné une fois, redessiné seulement si la valeur change.
    component Ring: Item {
        id: g
        property int value: -1
        property string label
        property color color
        property color trackColor
        property color labelColor
        property real taille: 0.4
        // 5 h en trait fin, semaine en trait épais : reconnus sans la couleur
        property bool epais: false
        readonly property real stroke: value >= 100 ? 1 : epais ? Math.max(3, width / 6) : Math.max(1.5, width / 13)
        readonly property real r: (width - stroke) / 2

        Shape {
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: g.trackColor
                strokeWidth: g.stroke
                fillColor: "transparent"
                PathAngleArc { centerX: g.width / 2; centerY: g.height / 2; radiusX: g.r; radiusY: g.r; startAngle: 0; sweepAngle: 360 }
            }
            ShapePath {
                strokeColor: g.value > 0 ? g.color : "transparent"
                strokeWidth: g.stroke
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                PathAngleArc {
                    centerX: g.width / 2; centerY: g.height / 2; radiusX: g.r; radiusY: g.r
                    startAngle: -90
                    sweepAngle: 3.6 * Math.min(100, Math.max(0, g.value))
                }
            }
        }
        // Centré sur le dessin des chiffres, pas sur la ligne de texte (Inter a une grande descente).
        TextMetrics { id: tm; font: lbl.font; text: g.label }
        Text {
            id: lbl
            x: Math.round((g.width - tm.tightBoundingRect.width) / 2 - tm.tightBoundingRect.x)
            y: Math.round((g.height - tm.tightBoundingRect.height) / 2 - tm.tightBoundingRect.y - baselineOffset)
            text: g.label
            color: g.labelColor
            font.pixelSize: Math.max(g.value >= 100 ? 6 : 7, Math.round(g.width * g.taille))
            font.weight: Font.Bold
            font.features: ({ "tnum": 1 })
        }
    }
}
