#ifndef CHAT_QT_SRC_SIDEBAR_PAGE_BAR_HPP
#define CHAT_QT_SRC_SIDEBAR_PAGE_BAR_HPP

#include <QFrame>

class QHBoxLayout;
class QLabel;
class QToolButton;

class sidebar_page_bar final : public QFrame
{
    Q_OBJECT

   public:
    sidebar_page_bar(QString const& title, QWidget* parent);

    void set_title(QString const& title);
    void add_action(QToolButton* button);
    void refresh_theme();

   signals:
    void back_requested();

   private:
    QToolButton* back_ = nullptr;
    QLabel* title_ = nullptr;
    QHBoxLayout* layout_ = nullptr;
};

#endif
