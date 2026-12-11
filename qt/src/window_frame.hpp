#ifndef CHAT_QT_SRC_WINDOW_FRAME_HPP
#define CHAT_QT_SRC_WINDOW_FRAME_HPP

#include <QList>
#include <QWidget>

class QStackedWidget;
class title_bar;

bool native_window_frame();

class window_frame final : public QWidget
{
    Q_OBJECT

   public:
    explicit window_frame(QWidget* parent);
    title_bar* title() const { return title_; }
    QStackedWidget& pages() const { return *pages_; }
    void apply_state(bool chatting, bool resizable);

   protected:
    void resizeEvent(QResizeEvent* event) override;

   private:
    void place_resize_grips();

    title_bar* title_ = nullptr;
    QStackedWidget* pages_ = nullptr;
    QList<QWidget*> grips_;
};

#endif
