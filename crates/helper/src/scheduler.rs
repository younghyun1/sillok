//! Wait for one absolute deadline or an earlier revision from the profile owner.

use super::{
    event::{Deadline, Event, Inbox},
    runtime::send,
};
use tokio::sync::watch;

/// No interval task is active when there are no armed alerts or retries.
pub async fn watch(mut deadlines: watch::Receiver<Deadline>, inbox: Inbox) {
    loop {
        let latest = *deadlines.borrow_and_update();
        if let Some(at) = latest.at {
            let event = tokio::select! {
                result=alarm(at)=>match result{
                    Ok(event)=>event,
                    Err(_)=>{
                        send(&inbox,Event::Fault("Native timer unavailable. Using a suspend-sensitive wait.")).await;
                        tokio::select!{
                            _=relative(at)=>Event::Wake,
                            result=deadlines.changed()=>if result.is_err(){return;}else{continue;}
                        }
                    }
                },
                result=deadlines.changed()=>if result.is_err(){return;}else{continue;}
            };
            send(&inbox, event).await;
        }
        if deadlines.changed().await.is_err() {
            return;
        }
    }
}

/// Used only where an absolute kernel deadline isn't available.
async fn relative(at: i64) {
    let wait = at
        .saturating_sub(jiff::Timestamp::now().as_millisecond())
        .max(0) as u64;
    tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
}

#[cfg(target_os = "linux")]
async fn alarm(at: i64) -> std::io::Result<Event> {
    use rustix::time::{
        Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
        timerfd_settime,
    };
    use tokio::io::unix::AsyncFd;
    let at = at.max(1);
    let fd = match timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let timer = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: at / 1000,
            tv_nsec: at % 1000 * 1_000_000,
        },
    };
    match timerfd_settime(
        &fd,
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        &timer,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    // SAFETY: this OwnedFd is moved into AsyncFd, never aliased or replaced.
    // The readiness guard is dropped before AsyncFd closes the timer.
    let file = match unsafe { AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE) } {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let mut ready = match file.readable().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut ticks = [0_u8; 8];
        match rustix::io::read(file.get_ref(), &mut ticks) {
            Ok(_) => return Ok(Event::Wake),
            Err(rustix::io::Errno::CANCELED) => return Ok(Event::Reconcile),
            Err(rustix::io::Errno::AGAIN) => ready.clear_ready(),
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(windows)]
async fn alarm(at: i64) -> std::io::Result<Event> {
    super::platform::win_clock::alarm(at).await
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn alarm(at: i64) -> std::io::Result<Event> {
    relative(at).await;
    Ok(Event::Wake)
}
