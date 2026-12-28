import QtQuick
import QtQuick.Controls

TextField {
    id: control
    required property var skin
    implicitHeight: 42
    leftPadding: 12
    rightPadding: 12
    font.pixelSize: control.skin.metrics.font.body
    color: control.skin.colors.text
    placeholderTextColor: control.skin.colors.text_secondary
    selectionColor: control.skin.colors.link
    selectByMouse: true
    background: Rectangle {
        radius: control.skin.metrics.radius.medium
        color: control.enabled ? control.skin.colors.surface : control.skin.colors.subtle
        border.width: control.activeFocus ? 2 : 1
        border.color: control.activeFocus ? control.skin.colors.focus : control.skin.colors.input_border
    }
}
