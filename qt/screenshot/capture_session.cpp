#include "capture_session.hpp"
#include "capture_overlay.hpp"

#include <QClipboard>
#include <QCursor>
#include <QDateTime>
#include <QDir>
#include <QFileDialog>
#include <QGuiApplication>
#include <QMessageBox>
#include <QPointer>
#include <QStandardPaths>

capture_session::capture_session(QList<screen_shot> shots, QObject* parent) : QObject(parent)
{
    for (auto& shot : shots)
    {
        auto& overlay = *overlays_.emplace_back(std::make_unique<capture_overlay>(std::move(shot)));
        connect(&overlay,
                &capture_overlay::selection_changed,
                this,
                [this, &overlay](bool selected)
                {
                    for (auto const& other : overlays_)
                    {
                        if (other.get() != &overlay)
                        {
                            other->set_locked(selected);
                        }
                    }
                });
        connect(&overlay,
                &capture_overlay::finish_requested,
                this,
                [this, &overlay]
                {
                    auto image = overlay.rendered();
                    if (dismiss())
                    {
                        emit captured(std::move(image));
                        emit closed();
                    }
                });
        connect(&overlay,
                &capture_overlay::copy_requested,
                this,
                [this, &overlay]
                {
                    QGuiApplication::clipboard()->setImage(overlay.rendered());
                    close();
                });
        connect(&overlay, &capture_overlay::save_requested, this, [this, &overlay] { save(overlay); });
        connect(&overlay, &capture_overlay::cancel_requested, this, &capture_session::close);
    }
}

capture_session::~capture_session() = default;

void capture_session::show()
{
    open_ = true;
    if (overlays_.empty())
    {
        close();
        return;
    }
    auto* target = overlays_.front().get();
    for (auto const& overlay : overlays_)
    {
        overlay->showFullScreen();
        if (overlay->geometry().contains(QCursor::pos()))
        {
            target = overlay.get();
        }
    }
    target->raise();
    target->activateWindow();
    target->setFocus();
}

void capture_session::save(capture_overlay& overlay)
{
    auto const image = overlay.rendered();
    auto const name = QDateTime::currentDateTime().toString(QStringLiteral("'截图_'yyyyMMdd_HHmmss'.png'"));
    auto const folder = QStandardPaths::writableLocation(QStandardPaths::PicturesLocation);
    QPointer<capture_session> const alive(this);
    QPointer<capture_overlay> const owner(&overlay);
    auto const path = QFileDialog::getSaveFileName(
        &overlay, QStringLiteral("保存截图"), QDir(folder).filePath(name), QStringLiteral("PNG 图片 (*.png);;JPEG 图片 (*.jpg *.jpeg)"));
    if (!alive || !owner || path.isEmpty())
    {
        return;
    }
    if (!image.save(path))
    {
        QMessageBox::warning(owner, QStringLiteral("保存截图"), QStringLiteral("无法保存到这个位置。"));
        if (owner)
        {
            owner->activateWindow();
        }
        return;
    }
    close();
}

bool capture_session::dismiss()
{
    if (!open_)
    {
        return false;
    }
    open_ = false;
    for (auto const& overlay : overlays_)
    {
        overlay->hide();
    }
    return true;
}

void capture_session::close()
{
    if (dismiss())
    {
        emit closed();
    }
}
