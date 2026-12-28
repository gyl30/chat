import QtQuick

Rectangle {
    id: header
    required property var skin
    readonly property var sidebar: skin.metrics.sidebar
    implicitHeight: sidebar.menu_button + sidebar.header_margins[1] + sidebar.header_margins[3]
    gradient: Gradient {
        GradientStop { position: 0; color: header.skin.header[0] }
        GradientStop { position: 1; color: header.skin.header[1] }
    }
    Rectangle {
        anchors.bottom: parent.bottom
        width: parent.width
        height: 1
        color: header.skin.colors.border
    }
}
