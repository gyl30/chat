#ifndef CHAT_QT_SRC_THEME_HPP
#define CHAT_QT_SRC_THEME_HPP

#include <QFont>
#include <QLabel>
#include <QSize>
#include <QString>

class QWidget;
class QDialog;
class QHBoxLayout;
class QLineEdit;

class feedback_label final : public QLabel
{
    Q_OBJECT
   public:
    explicit feedback_label(QWidget* parent = nullptr);
    void show_error(QString message);
    void show_status(QString message);

   private:
    void mark_error(bool error);

    QObject notification_;
};

namespace chat_theme
{

inline constexpr int kWindowResizeBorder = 5;
inline constexpr int kRadiusSmall = 4;
inline constexpr int kRadiusMedium = 8;
inline constexpr int kRadiusLarge = 12;
inline constexpr int kWindowRadius = kRadiusMedium;
inline constexpr int kDialogRadius = kRadiusLarge;
inline constexpr int kMenuRadius = kRadiusMedium;
inline constexpr int kPopupRadius = kRadiusMedium;
inline constexpr QSize kLoginWindowSize{380, 540};
inline constexpr int kAuthCardWidth = kLoginWindowSize.width() - 2 * kWindowResizeBorder;
inline constexpr int kAuthPadding = 36;
inline constexpr int kAuthSpacing = 12;
inline constexpr int kLoginAvatarSize = 88;

inline constexpr int kDialogPadding = 24;
inline constexpr int kDialogSpacing = 12;
inline constexpr int kDialogNarrowWidth = 420;
inline constexpr int kDialogMediumWidth = 480;
inline constexpr int kDialogWideWidth = 720;

inline constexpr int kDialogRowHeight = 66;
inline constexpr int kDialogAvatarSize = 46;
inline constexpr int kDialogLeft = 15;
inline constexpr int kDialogAvatarTop = (kDialogRowHeight - kDialogAvatarSize) / 2;
inline constexpr int kDialogTextLeft = 72;
inline constexpr int kDialogNameTop = 12;
inline constexpr int kDialogPreviewTop = 36;
inline constexpr int kDialogRight = 15;
inline constexpr int kDialogUnreadHeight = 19;
inline constexpr int kDialogUnreadPadding = 5;
inline constexpr int kDialogUnreadGap = 4;
inline constexpr int kUserRowHeight = 56;
inline constexpr int kMemberRowHeight = 62;

inline constexpr int kFontSmall = 12;
inline constexpr int kFontMeta = 13;
inline constexpr int kFontBody = 14;
inline constexpr int kFontTitle = 15;
inline constexpr int kFontLarge = 17;
inline constexpr int kFontDisplay = 20;
inline constexpr int kFontEmoji = 22;
inline constexpr int kWeightRegular = 400;
inline constexpr int kWeightSemibold = 600;
inline constexpr char const* kFontFamilies = "\"Noto Sans\", \"Noto Sans CJK SC\", sans-serif";

inline constexpr int kMessageMaxWidth = 544;
inline constexpr int kMessageAvatarSize = 36;
inline constexpr int kMessageAvatarSkip = 44;
inline constexpr int kMessageSideMargin = 24;
inline constexpr int kMessagePaddingHorizontal = 11;
inline constexpr int kMessagePaddingVertical = 8;
inline constexpr int kMessageMarginTop = 11;
inline constexpr int kMessageMarginTopAttached = 0;
inline constexpr int kMessageMarginBottom = 3;
inline constexpr int kMessageRadius = 16;
inline constexpr int kMessageAttachedRadius = 7;
inline constexpr int kMessageTailWidth = 6;
inline constexpr int kMessageTailHeight = 9;
inline constexpr int kMessageTimeGap = 8;
inline constexpr int kMessageNameGap = 3;
inline constexpr int kMessageDateHeight = 24;
inline constexpr int kMessageDateMarginTop = 14;
inline constexpr int kMessageDateMarginBottom = 8;
inline constexpr int kMessageHoverAlpha = 12;

inline constexpr QSize kToolbarIcon{24, 24};
inline constexpr QSize kActionIcon{20, 20};
inline constexpr int kMenuIconSize = 22;
inline constexpr int kMenuAvatarSize = 28;

inline constexpr int kComposeButtonWidth = 40;
inline constexpr int kComposeButtonHeight = 40;
inline constexpr int kComposeFieldMinHeight = 44;

inline constexpr int kRadiusScrollHandle = 3;
inline constexpr int kRadiusRadio = 9;
inline constexpr int kRadiusRemoveButton = 11;
inline constexpr int kRadiusStatusPill = 13;
inline constexpr int kRadiusRequestPill = 15;
inline constexpr int kRadiusPill = 18;
inline constexpr int kRadiusRoundButton = 18;
inline constexpr int kRadiusRowAvatar = kDialogAvatarSize / 2;
inline constexpr int kRadiusGroupBadge = 24;
inline constexpr int kRadiusIntroIcon = 28;
inline constexpr int kRadiusLoginAvatar = kLoginAvatarSize / 2;

}

QString chat_style_sheet();
QFont chat_font(QFont base, int pixel_size, bool semibold = false);
QLabel* dialog_title(QDialog& dialog, QString title);
void round_window(QWidget& window, int radius);
void round_popups();
void dock_popup(QDialog& dialog);
QHBoxLayout* frame_dialog(QDialog& dialog, bool resizable = true);
int list_dialog_height(QWidget const& anchor);
void style_search_field(QLineEdit& field);
QString prompt_text(QWidget* parent, QString const& title, QString const& label, QString const& initial, bool& accepted, bool multiline = false);
bool confirm_action(
    QWidget* parent, QString const& title, QString const& text, QString const& action, QString const& cancel = QStringLiteral("取消"));

#endif
