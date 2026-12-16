#ifndef CHAT_QT_SCREENSHOT_CAPTURE_SESSION_HPP
#define CHAT_QT_SCREENSHOT_CAPTURE_SESSION_HPP

#include "screen_grabber.hpp"

#include <memory>
#include <vector>
#include <QObject>

class capture_overlay;

class capture_session final : public QObject
{
    Q_OBJECT

   public:
    explicit capture_session(QList<screen_shot> shots, QObject* parent = nullptr);
    ~capture_session() override;
    void show();

   signals:
    void captured(QImage image);
    void closed();

   private:
    void save(capture_overlay& overlay);
    bool dismiss();
    void close();

    std::vector<std::unique_ptr<capture_overlay>> overlays_;
    bool open_ = false;
};

#endif
