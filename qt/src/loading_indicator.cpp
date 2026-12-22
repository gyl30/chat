#include "loading_indicator.hpp"
#include "theme_manager.hpp"

#include <algorithm>

#include <QPainter>
#include <QPen>
#include <QTimer>
#include <QVariantAnimation>

namespace
{
constexpr int kDelayMs = 300;
constexpr int kTurnMs = 900;
constexpr int kArcSize = 18;
constexpr int kArcStroke = 2;
constexpr int kArcSpan = 270;
constexpr int kGap = 8;
constexpr int kMargin = 6;
}

loading_indicator::loading_indicator(QWidget* parent) : QWidget(parent), delay_(new QTimer(this)), spin_(new QVariantAnimation(this))
{
    setObjectName(QStringLiteral("loadingIndicator"));
    setAttribute(Qt::WA_TransparentForMouseEvents);
    setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Fixed);
    delay_->setSingleShot(true);
    delay_->setInterval(kDelayMs);
    spin_->setStartValue(0);
    spin_->setEndValue(360);
    spin_->setDuration(kTurnMs);
    spin_->setLoopCount(-1);
    connect(delay_,
            &QTimer::timeout,
            this,
            [this]
            {
                spin_->start();
                update();
            });
    connect(spin_, &QVariantAnimation::valueChanged, this, [this] { update(); });
    hide();
}

void loading_indicator::start(QString const& text)
{
    text_ = text;
    setAccessibleName(text);
    updateGeometry();
    update();
    if (isHidden())
    {
        delay_->start();
        show();
    }
}

void loading_indicator::stop()
{
    delay_->stop();
    spin_->stop();
    hide();
}

QSize loading_indicator::sizeHint() const
{
    auto const text_width = text_.isEmpty() ? 0 : kGap + fontMetrics().horizontalAdvance(text_);
    return {kArcSize + text_width + 2 * kMargin, std::max(kArcSize, fontMetrics().height()) + 2 * kMargin};
}

QSize loading_indicator::minimumSizeHint() const { return sizeHint(); }

void loading_indicator::paintEvent(QPaintEvent*)
{
    if (spin_->state() != QAbstractAnimation::Running)
    {
        return;
    }
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    auto const left = (width() - sizeHint().width()) / 2 + kMargin;
    QRectF const arc(left, (height() - kArcSize) / 2.0, kArcSize, kArcSize);
    auto const inset = kArcStroke / 2.0;
    painter.setPen(QPen(themed("accent"), kArcStroke, Qt::SolidLine, Qt::RoundCap));
    painter.drawArc(arc.adjusted(inset, inset, -inset, -inset), -spin_->currentValue().toInt() * 16, kArcSpan * 16);
    if (!text_.isEmpty())
    {
        painter.setPen(palette().color(foregroundRole()));
        painter.drawText(rect().adjusted(left + kArcSize + kGap, 0, 0, 0), Qt::AlignLeft | Qt::AlignVCenter, text_);
    }
}
