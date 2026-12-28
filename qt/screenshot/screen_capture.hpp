#ifndef CHAT_QT_SCREENSHOT_SCREEN_CAPTURE_HPP
#define CHAT_QT_SCREENSHOT_SCREEN_CAPTURE_HPP

#include <memory>
#include <QImage>
#include <QObject>

class capture_session;
class screen_grabber;

class screen_capture final : public QObject
{
    Q_OBJECT

   public:
    explicit screen_capture(QObject* parent = nullptr);
    ~screen_capture() override;
    void start();

   signals:
    void captured(QImage image);
    void failed();
    void closed();

   private:
    std::unique_ptr<screen_grabber> grabber_;
    std::unique_ptr<capture_session> session_;
};

#endif
