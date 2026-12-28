import QtQuick
import QtQuick.Controls

Button {
    id: control
    required property var skin
    property bool primary: false
    property bool destructive: false
    horizontalPadding: 15
    implicitHeight: 38
    font.pixelSize: control.skin.metrics.font.body
    opacity: enabled ? 1 : 0.5
    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        elide: Text.ElideRight
        font: control.font
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        color: control.primary ? control.skin.colors.on_accent
               : control.down || control.hovered ? control.skin.colors.text
               : control.destructive ? control.skin.colors.danger : control.skin.colors.link
    }
    background: Rectangle {
        radius: control.skin.metrics.radius.medium
        color: control.primary ? (control.down ? control.skin.colors.accent_pressed : control.hovered ? control.skin.colors.accent_hover : control.skin.colors.accent)
                               : control.down || control.hovered ? control.skin.colors.selected : control.skin.colors.subtle
        border.color: control.visualFocus ? control.skin.colors.focus : "transparent"
    }
}
