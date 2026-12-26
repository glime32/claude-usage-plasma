// Dort jusqu'au signal de poser-widget : aucune minuterie.
import QtQuick
import org.kde.plasma.plasmoid
import org.kde.plasma.workspace.dbus as DBus

Item {
    id: guet
    property var mince: null

    DBus.SignalWatcher {
        busType: DBus.BusType.Session
        service: "org.glime.Widgets"
        path: "/" + Plasmoid.pluginName.replace(/\./g, "/")
        iface: "org.glime.Widgets"
        function dbusCharger(adresse) {
            guet.mince.charger(String(adresse), erreur => guet.repondre(String(adresse), erreur));
        }
    }

    function repondre(adresse, erreur) {
        DBus.SessionBus.asyncCall({
            service: "org.glime.Widgets",
            path: "/org/glime/Widgets",
            iface: "org.glime.Widgets",
            member: "Repondre",
            arguments: [new DBus.string(adresse), new DBus.string(erreur)],
            signature: "(ss)"
        });
    }
}
