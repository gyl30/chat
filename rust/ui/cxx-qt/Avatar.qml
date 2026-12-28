import QtQuick
import QtQuick.Controls

Rectangle {
    id: avatar
    required property var skin
    required property var dataItem
    required property int edge
    property int textSize: Math.floor(edge * 9 / 22)
    implicitWidth: edge
    implicitHeight: edge
    radius: edge * skin.metrics.radius.avatar_percent / 100
    border.width: skin.metrics.radius.avatar_frame
    border.color: skin.colors.avatar_frame
    color: skin.avatars[dataItem.avatar_index]
    Label {
        anchors.centerIn: parent
        text: avatar.dataItem.initial
        textFormat: Text.PlainText
        font.pixelSize: avatar.textSize
        font.weight: Font.DemiBold
        color: avatar.skin.colors.avatar_text
    }
}
