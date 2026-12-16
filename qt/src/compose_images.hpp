#ifndef CHAT_QT_SRC_COMPOSE_IMAGES_HPP
#define CHAT_QT_SRC_COMPOSE_IMAGES_HPP

#include <QImage>
#include <QList>
#include <QWidget>

class QHBoxLayout;

class compose_images final : public QWidget
{
    Q_OBJECT

   public:
    static constexpr int kMaxImages = 9;

    explicit compose_images(QWidget* parent = nullptr);

    void set_images(QList<QImage> images);
    QList<QImage> const& images() const { return images_; }
    void refresh_theme();

   signals:
    void changed();

   private:
    void rebuild();
    void remove(int position);

    QList<QImage> images_;
    QHBoxLayout* row_ = nullptr;
};

#endif
