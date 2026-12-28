use super::{Active, Alert, EXPIRY};
use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSArray, NSError, NSString, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock, mpsc},
    time::Duration,
};

static ACTIVE: Mutex<Active> = Mutex::new(Active(VecDeque::new()));

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ChatNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _center: &UNUserNotificationCenter,
            notification: &UNNotification,
            complete: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let id = notification.request().identifier().to_string();
            let options = if ACTIVE.lock().unwrap().is_live(&id) {
                UNNotificationPresentationOptions::Banner
            } else {
                UNNotificationPresentationOptions::empty()
            };
            complete.call((options,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn respond(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            complete: &DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            // SAFETY: UserNotifications 框架持有此常量，生命周期覆盖整个进程。
            let clicked =
                &*response.actionIdentifier() == unsafe { UNNotificationDefaultActionIdentifier };
            ACTIVE.lock().unwrap().respond(&id, clicked);
            complete.call(());
        }
    }
);

fn authorize(center: &UNUserNotificationCenter) -> bool {
    let (tx, rx) = mpsc::sync_channel(1);
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert,
        &RcBlock::new(move |granted: Bool, error: *mut NSError| {
            let _ = tx.try_send(error.is_null() && granted.as_bool());
        }),
    );
    rx.recv_timeout(EXPIRY).unwrap_or(false)
}

fn withdraw(center: &UNUserNotificationCenter, ids: &[String]) {
    let ids = ids
        .iter()
        .map(|id| NSString::from_str(id))
        .collect::<Vec<_>>();
    let ids = NSArray::from_retained_slice(&ids);
    center.removePendingNotificationRequestsWithIdentifiers(&ids);
    center.removeDeliveredNotificationsWithIdentifiers(&ids);
}

fn post(center: &UNUserNotificationCenter, alert: Alert) {
    let id = NSUUID::new().UUIDString();
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&alert.title));
    content.setBody(&NSString::from_str(&alert.body));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    let id = id.to_string();
    let evicted = ACTIVE.lock().unwrap().register(id.clone(), alert.scope);
    if let Some(evicted) = evicted {
        withdraw(center, &[evicted]);
    }
    center.addNotificationRequest_withCompletionHandler(
        &request,
        Some(&RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                ACTIVE.lock().unwrap().respond(&id, false);
            } else if !ACTIVE.lock().unwrap().is_live(&id) {
                withdraw(
                    &UNUserNotificationCenter::currentNotificationCenter(),
                    std::slice::from_ref(&id),
                );
            }
        })),
    );
}

pub(super) fn run(rx: mpsc::Receiver<Alert>) {
    // 通知中心只弱引用委托。整个进程共用一个实例，不覆盖其他框架已有的委托。
    static DELEGATE: OnceLock<Retained<Delegate>> = OnceLock::new();
    let center = UNUserNotificationCenter::currentNotificationCenter();
    if center.delegate().is_none() {
        let delegate = DELEGATE.get_or_init(|| {
            let this = Delegate::alloc().set_ivars(());
            // SAFETY: Delegate 继承 NSObject 的无参初始化器，已初始化全部 ivars。
            unsafe { msg_send![super(this), init] }
        });
        center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    }
    let mut authorized = false;
    loop {
        let expired = ACTIVE.lock().unwrap().expire();
        if !expired.is_empty() {
            autoreleasepool(|_| withdraw(&center, &expired));
        }
        let alert = if ACTIVE.lock().unwrap().0.is_empty() {
            let Ok(alert) = rx.recv() else { return };
            alert
        } else {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(alert) => alert,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        if !alert.is_current() {
            continue;
        }
        if !authorized {
            authorized = autoreleasepool(|_| authorize(&center));
            if !authorized || !alert.is_current() {
                continue;
            }
        }
        autoreleasepool(|_| post(&center, alert));
    }
}
