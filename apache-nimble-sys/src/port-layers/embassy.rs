use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_futures::select::{select, Either};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};

use crate::driver;

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

// NimBLE calls many of these functions from its interrupt handlers. Do not log in them: the
// interrupt can come in the middle of another log message, and defmt panics when it is used
// reentrantly.

// Init

#[no_mangle]
pub extern "C" fn ble_npl_os_started() -> bool {
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_get_current_task_id(evq: *mut ble_npl_eventq) -> *mut () {
    unimplemented!()
}

// Event Queue

struct EventQueueState {
    q: Channel<CriticalSectionRawMutex, *mut ble_npl_event, 16>,
    taken: AtomicBool,
}

const EQ: EventQueueState = EventQueueState {
    q: Channel::new(),
    taken: AtomicBool::new(false),
};

static mut EQ_POOL: [EventQueueState; 8] = [EQ; 8];

#[repr(C)]
#[no_mangle]
pub struct ble_npl_eventq {
    ch: &'static EventQueueState,
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_eventq_init(evq: *mut ble_npl_eventq) {
    if let Some(q) = EQ_POOL.iter().find(|q| {
        q.taken
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }) {
        evq.write(ble_npl_eventq { ch: q });
    } else {
        panic!("no more event queues")
    };
}

/// Async replacement for nimble's ble_npl_eventq_get function.
///
/// We need to yield / context switch to other tasks from this function. Normally, this would be an
/// `extern "C"` function like the rest of the port layer functions, but unfortunately there isn't
/// a way (AFAIK) to yield for other tasks in a non-async function. As a result, functions that
/// call to `ble_npl_eventq_get` in the nimble code will need to be re-written in rust to be async.
/// (not a lot thankfully)
pub async unsafe fn ble_npl_eventq_get(
    evq: *mut ble_npl_eventq,
    tmo: ble_npl_time_t,
) -> *mut ble_npl_event {
    // it can be possible for the event queue to be in a state where there is always something to
    // dequeue between iterations, which causes other tasks to not be able to run.
    embassy_futures::yield_now().await;

    let ev = if (tmo == 0) {
        (*evq).ch.q.try_receive().unwrap_or(null_mut())
    } else if (tmo == u32::MAX) {
        (*evq).ch.q.receive().await
    } else {
        match select((*evq).ch.q.receive(), Timer::after_ticks(tmo as u64)).await {
            Either::First(ptr) => ptr,
            Either::Second(_) => null_mut(),
        }
    };

    if !ev.is_null() {
        (*ev).queued = false;
    }

    ev
}

/// Does nothing if the event is already in a queue. NimBLE relies on that.
#[no_mangle]
pub unsafe extern "C" fn ble_npl_eventq_put(evq: *mut ble_npl_eventq, ev: *mut ble_npl_event) {
    driver::cs_internal::with_fn(|| {
        if (*ev).queued {
            return;
        }
        (*ev).queued = true;
        if (*evq).ch.q.try_send(ev).is_err() {
            panic!("event queue full");
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_eventq_remove(evq: *mut ble_npl_eventq, ev: *mut ble_npl_event) {
    // for the same reason as the FreeRTOS port, we have no way of picking out a specific item from
    // the channel, so we just remove everything and put them back, except for the item we want to
    // remove.
    driver::cs_internal::with_fn(|| {
        if !(*ev).queued {
            return;
        }
        for _ in 0..(*evq).ch.q.len() {
            let Ok(pulled) = (*evq).ch.q.try_receive() else {
                break;
            };
            if !core::ptr::eq(pulled, ev) {
                // This cannot fail: there is now room for one.
                let _ = (*evq).ch.q.try_send(pulled);
            }
        }
        (*ev).queued = false;
    });
}

// Events

#[repr(C)]
#[no_mangle]
pub struct ble_npl_event {
    event_fn: *mut ble_npl_event_fn,
    arg_ptr: *mut (),
    queued: bool,
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_event_run(ev: *mut ble_npl_event) {
    // trace!("event run: {}", ev);
    let event_fn = core::mem::transmute::<_, ble_npl_event_fn>((*ev).event_fn);
    if let Some(handler) = event_fn {
        handler(ev)
    }
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_event_init(
    ev: *mut ble_npl_event,
    fn_: *mut ble_npl_event_fn,
    arg: *mut (),
) {
    ev.write_bytes(0, 1);
    (*ev).queued = false;
    (*ev).arg_ptr = arg;
    (*ev).event_fn = fn_;
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_event_is_queued(ev: *mut ble_npl_event) -> bool {
    // trace!("is_queued: {}", ev);
    (*ev).queued
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_event_get_arg(ev: *mut ble_npl_event) -> *mut () {
    // trace!("get_arg: {}", ev);
    (*ev).arg_ptr
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_event_set_arg(ev: *mut ble_npl_event, arg: *mut ()) {
    // trace!("set_arg: {}", ev);
    (*ev).arg_ptr = arg;
}

// Mutexes

#[repr(C)]
#[no_mangle]
pub struct ble_npl_mutex {
    dummy: &'static (),
}

#[no_mangle]
pub extern "C" fn ble_npl_mutex_init(mu: *mut ble_npl_mutex) -> ble_npl_error_t {
    // trace!("mutex init");
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_mutex_pend(
    mu: *mut ble_npl_mutex,
    timeout: ble_npl_time_t,
) -> ble_npl_error_t {
    // trace!("mutex pend");
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_mutex_release(mu: *mut ble_npl_mutex) -> ble_npl_error_t {
    // trace!("mutex release");
    unimplemented!()
}

// Semaphores

#[repr(C)]
#[no_mangle]
pub struct ble_npl_sem {
    dummy: &'static (),
}

#[no_mangle]
pub extern "C" fn ble_npl_sem_init(sem: *mut ble_npl_sem, tokens: u16) -> ble_npl_error_t {
    // trace!("sem init");
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_sem_pend(
    sem: *mut ble_npl_sem,
    timeout: ble_npl_time_t,
) -> ble_npl_error_t {
    // trace!("sem pend");
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_sem_release(sem: *mut ble_npl_sem) -> ble_npl_error_t {
    // trace!("sem release");
    unimplemented!()
}

#[no_mangle]
pub extern "C" fn ble_npl_sem_get_count(sem: *mut ble_npl_sem) -> u16 {
    // trace!("sem count");
    unimplemented!()
}

// Callouts

/// The active callouts, as a linked list. Use it only inside `cs_internal`.
static mut CALLOUTS: *mut ble_npl_callout = null_mut();

/// Tells [`run_callouts`] that there is a new callout.
static CALLOUTS_CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

#[repr(C)]
#[no_mangle]
pub struct ble_npl_callout {
    active: bool,
    expires_at: u32,
    event_queue: *mut ble_npl_eventq,
    event: ble_npl_event,
    next: *mut ble_npl_callout,
}

/// Takes a callout out of the list, if it is there.
///
/// Safety: call this only inside `cs_internal`.
unsafe fn unlink_callout(c: *mut ble_npl_callout) {
    let mut link = &raw mut CALLOUTS;
    while !(*link).is_null() {
        if core::ptr::eq(*link, c) {
            *link = (*c).next;
            return;
        }
        link = &raw mut (**link).next;
    }
}

/// Queues the events of the callouts that have expired, and returns the time until the next one.
fn expire_callouts() -> Option<Duration> {
    let mut soonest: Option<u32> = None;
    unsafe {
        driver::cs_internal::with_fn(|| {
            let now = ble_npl_time_get();
            let mut link = &raw mut CALLOUTS;
            while !(*link).is_null() {
                let c = *link;
                // The ticks wrap around.
                let left = (*c).expires_at.wrapping_sub(now) as i32;
                if left <= 0 {
                    *link = (*c).next;
                    (*c).active = false;
                    ble_npl_eventq_put((*c).event_queue, &raw mut (*c).event);
                } else {
                    let left = left as u32;
                    soonest = Some(soonest.map_or(left, |s| s.min(left)));
                    link = &raw mut (*c).next;
                }
            }
        });
    }
    soonest.map(|ticks| Duration::from_ticks(ticks as u64))
}

/// Runs the callouts. They do not expire unless a task runs this.
pub async fn run_callouts() -> ! {
    loop {
        match expire_callouts() {
            Some(left) => {
                select(CALLOUTS_CHANGED.wait(), Timer::after(left)).await;
            }
            None => CALLOUTS_CHANGED.wait().await,
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_init(
    c: *mut ble_npl_callout,
    evq: *mut ble_npl_eventq,
    ev_cb: *mut ble_npl_event_fn,
    ev_arg: *mut (),
) {
    driver::cs_internal::with_fn(|| {
        // NimBLE initializes the callouts of a connection again for each new one.
        unlink_callout(c);
        c.write_bytes(0, 1);
        (*c).event_queue = evq;
        ble_npl_event_init(&raw mut (*c).event, ev_cb, ev_arg);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_reset(
    c: *mut ble_npl_callout,
    ticks: ble_npl_time_t,
) -> ble_npl_error_t {
    driver::cs_internal::with_fn(|| {
        ble_npl_callout_stop(c);
        (*c).expires_at = ble_npl_time_get().wrapping_add(ticks);
        (*c).active = true;
        (*c).next = CALLOUTS;
        CALLOUTS = c;
    });
    CALLOUTS_CHANGED.signal(());
    ble_npl_error_BLE_NPL_OK
}

/// Also takes back the event of a callout that has expired, if nothing has handled it yet.
#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_stop(co: *mut ble_npl_callout) {
    driver::cs_internal::with_fn(|| {
        unlink_callout(co);
        (*co).active = false;
        if (*co).event.queued {
            ble_npl_eventq_remove((*co).event_queue, &raw mut (*co).event);
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_is_active(c: *mut ble_npl_callout) -> bool {
    (*c).active
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_get_ticks(co: *mut ble_npl_callout) -> ble_npl_time_t {
    (*co).expires_at
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_callout_remaining_ticks(
    co: *mut ble_npl_callout,
    time: ble_npl_time_t,
) -> ble_npl_time_t {
    let left = (*co).expires_at.wrapping_sub(time);
    if (left as i32) < 0 {
        0
    } else {
        left
    }
}

// Timing

#[no_mangle]
pub extern "C" fn ble_npl_time_get() -> u32 {
    // trace!("time get");
    Instant::now().as_ticks() as u32
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_time_ms_to_ticks(
    ms: u32,
    out_ticks: *mut ble_npl_time_t,
) -> ble_npl_error_t {
    // trace!("time ms to ticks");
    *out_ticks = Instant::from_millis(ms as u64).as_ticks() as u32;
    ble_npl_error_BLE_NPL_OK
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_time_ticks_to_ms(
    ticks: ble_npl_time_t,
    out_ms: *mut u32,
) -> ble_npl_error_t {
    // trace!("time ticks to ms");
    *out_ms = Instant::from_ticks(ticks as u64).as_millis() as u32;
    ble_npl_error_BLE_NPL_OK
}

#[no_mangle]
pub extern "C" fn ble_npl_time_ms_to_ticks32(ms: u32) -> ble_npl_time_t {
    // trace!("time ms to ticks 32");
    Instant::from_millis(ms as u64).as_ticks() as u32
}

#[no_mangle]
pub extern "C" fn ble_npl_time_ticks_to_ms32(ticks: ble_npl_time_t) -> u32 {
    // trace!("time ticks to ms 32");
    Instant::from_ticks(ticks as u64).as_millis() as u32
}

/// Used to set up interrupt handlers. This is only really used for the controller driver.
#[no_mangle]
pub extern "C" fn ble_npl_hw_set_isr(
    irqn: cty::c_int,
    addr: ::core::option::Option<unsafe extern "C" fn()>,
) {
    driver::set_isr(irqn, addr);
}

// Critical Section

/// Note: it's possible for nimble to created nested critical sections. If we are trying to
/// `acquire` again when we are already in a critical section, we return 1, so that the
/// corresponding `release` call doesn't end the critical section early. We assume single core
/// usage.
#[no_mangle]
pub unsafe extern "C" fn ble_npl_hw_enter_critical() -> u32 {
    if driver::cs_internal::acquire() {
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn ble_npl_hw_exit_critical(ctx: u32) {
    driver::cs_internal::release(ctx == 1);
}

#[no_mangle]
pub extern "C" fn ble_npl_hw_is_in_critical() -> bool {
    driver::cs_internal::CS_FLAG.load(Ordering::Relaxed)
}
