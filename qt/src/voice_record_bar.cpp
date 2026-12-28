#include "voice_record_bar.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QToolButton>

#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "voice_presentation.hpp"

voice_record_bar::voice_record_bar(QIcon const& send_icon, QWidget* parent) : QFrame(parent)
{
    setObjectName(QStringLiteral("voiceRecordBar"));
    auto const& compose = chat_theme::metrics().compose;
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(compose.rows_margins);
    layout->setSpacing(compose.field_spacing);
    auto* dot = new QLabel(this);
    dot->setObjectName(QStringLiteral("recordingDot"));
    dot->setFixedSize(10, 10);
    time_ = new QLabel(voice_clock_text(0), this);
    time_->setObjectName(QStringLiteral("recordingTime"));
    time_->setAccessibleName(QStringLiteral("录音时长"));
    auto* hint = new QLabel(QStringLiteral("正在录音…"), this);
    hint->setObjectName(QStringLiteral("recordingHint"));
    auto make_button = [this, &compose](QString const& name, QString const& label)
    {
        auto* button = new QToolButton(this);
        button->setObjectName(name);
        button->setAccessibleName(label);
        button->setToolTip(label);
        button->setIconSize(chat_theme::metrics().icon.toolbar_size());
        button->setFixedSize(compose.button_width, compose.button_height);
        button->setCursor(Qt::PointingHandCursor);
        return button;
    };
    cancel_ = make_button(QStringLiteral("cancelRecordingButton"), QStringLiteral("取消录音"));
    send_ = make_button(QStringLiteral("sendRecordingButton"), QStringLiteral("发送语音"));
    refresh_theme(send_icon);
    layout->addSpacing(compose.field_spacing * 2);
    layout->addWidget(dot, 0, Qt::AlignVCenter);
    layout->addWidget(time_, 0, Qt::AlignVCenter);
    layout->addWidget(hint, 1, Qt::AlignVCenter);
    layout->addWidget(cancel_, 0, Qt::AlignVCenter);
    layout->addWidget(send_, 0, Qt::AlignVCenter);
    setMinimumHeight(compose.field_min_height + compose.rows_margins.top() + compose.rows_margins.bottom());
    connect(cancel_, &QToolButton::clicked, this, &voice_record_bar::cancel_requested);
    connect(send_, &QToolButton::clicked, this, &voice_record_bar::send_requested);
}

void voice_record_bar::set_elapsed(qint64 duration_ms) { time_->setText(voice_clock_text(duration_ms)); }

void voice_record_bar::refresh_theme(QIcon const& send_icon)
{
    cancel_->setIcon(svg_icon(u"close", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    send_->setIcon(send_icon);
}
