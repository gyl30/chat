#ifndef CHAT_QT_SRC_SCREENSHOT_DIALOG_HPP
#define CHAT_QT_SRC_SCREENSHOT_DIALOG_HPP

#include <QDialog>
#include <QImage>
#include <QVariantMap>

class QLabel;
class QPushButton;
class screenshot_preview;

class screenshot_dialog final : public QDialog
{
    Q_OBJECT

   public:
    explicit screenshot_dialog(QWidget* parent);
    ~screenshot_dialog() override;
    void request_screenshot();
    QImage selected_image() const;

   private slots:
    void portal_response(uint code, QVariantMap values);

   private:
    void show_image(QImage image);

    screenshot_preview* preview_;
    QLabel* status_;
    QPushButton* send_;
    QString request_path_;
};

#endif
