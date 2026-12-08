#ifndef CHAT_QT_SRC_FILE_PRESENTATION_HPP
#define CHAT_QT_SRC_FILE_PRESENTATION_HPP

#include <QMetaType>
#include <QString>

class QFont;
class QPainter;
class QRect;

enum class file_action
{
    kNone,
    kDownload,
    kPause,
    kResume,
    kCancel,
    kOpen,
};

struct file_transfer
{
    file_action action = file_action::kNone;
    QString status;
    double progress = -1;
};

Q_DECLARE_METATYPE(file_transfer)

inline constexpr int kFileRowHeight = 56;
QString file_size(qint64 bytes);
void paint_file_row(QPainter& painter,
                    QRect const& rect,
                    QFont font,
                    QString const& name,
                    QString const& details,
                    file_transfer const& transfer = {},
                    QStringView glyph = u"attach");

#endif
