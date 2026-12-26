import QtQuick
import QtQuick.Layouts

Loader {
    property Component vue

    readonly property bool collapseMarginsHint: item?.collapseMarginsHint ?? false

    focus: true
    sourceComponent: vue

    Layout.minimumWidth: item ? item.Layout.minimumWidth : 0
    Layout.minimumHeight: item ? item.Layout.minimumHeight : 0
    Layout.preferredWidth: item ? item.Layout.preferredWidth : -1
    Layout.preferredHeight: item ? item.Layout.preferredHeight : -1
    Layout.maximumWidth: item ? item.Layout.maximumWidth : Infinity
    Layout.maximumHeight: item ? item.Layout.maximumHeight : Infinity
    Layout.fillWidth: item ? item.Layout.fillWidth : false
    Layout.fillHeight: item ? item.Layout.fillHeight : false
}
