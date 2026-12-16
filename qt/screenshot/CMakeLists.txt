add_library(chat_screenshot STATIC
    annotation.cpp
    annotation.hpp
    capture_overlay.cpp
    capture_overlay.hpp
    capture_session.cpp
    capture_session.hpp
    capture_toolbar.cpp
    capture_toolbar.hpp
    screen_capture.cpp
    screen_capture.hpp
    screen_grabber.cpp
    screen_grabber.hpp
)

qt_add_resources(chat_screenshot capture_icons
    PREFIX "/capture-icons"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}/icons"
    FILES
        icons/arrow.svg
        icons/close.svg
        icons/copy.svg
        icons/ellipse.svg
        icons/finish.svg
        icons/mosaic.svg
        icons/pen.svg
        icons/rectangle.svg
        icons/save.svg
        icons/text.svg
        icons/undo.svg
)

set_target_properties(chat_screenshot PROPERTIES AUTOMOC ON)
target_compile_options(chat_screenshot PRIVATE -Wall -Wextra -Wpedantic)
target_include_directories(chat_screenshot PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}")
target_link_libraries(chat_screenshot PUBLIC Qt6::Widgets PRIVATE Qt6::Svg)

if(TARGET Qt6::DBus)
    target_sources(chat_screenshot PRIVATE portal_screen_grabber.cpp portal_screen_grabber.hpp)
    target_link_libraries(chat_screenshot PRIVATE Qt6::DBus)
    target_compile_definitions(chat_screenshot PRIVATE CHAT_HAVE_DBUS)
endif()
