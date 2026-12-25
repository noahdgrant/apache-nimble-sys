use nrf_pac as pac;

use defmt::{error, trace};
use pac::interrupt;

pub fn set_isr(irqn: cty::c_int, addr: ::core::option::Option<unsafe extern "C" fn()>) {
    match irqn {
        _ if irqn == pac::Interrupt::RADIO as i32 => unsafe { RADIO_HANDLER = addr },
        _ if irqn == pac::Interrupt::RNG as i32 => unsafe { RNG_HANDLER = addr },
        _ if irqn == pac::Interrupt::RTC0 as i32 => unsafe { RTC0_HANDLER = addr },
        _ => {
            error!("Nimble attempted to set unhandled irqn: {}", irqn);
        }
    }
}

static mut RADIO_HANDLER: ::core::option::Option<unsafe extern "C" fn()> = None;

#[interrupt]
unsafe fn RADIO() {
    if let Some(handler) = RADIO_HANDLER {
        handler()
    }
}

static mut RNG_HANDLER: ::core::option::Option<unsafe extern "C" fn()> = None;

#[interrupt]
unsafe fn RNG() {
    if let Some(handler) = RNG_HANDLER {
        handler()
    }
}

static mut RTC0_HANDLER: ::core::option::Option<unsafe extern "C" fn()> = None;

#[interrupt]
unsafe fn RTC0() {
    if let Some(handler) = RTC0_HANDLER {
        handler()
    }
}

/// This critical section is used internally by nimble through
/// [`crate::ble_npl_hw_enter_critical`], and [`crate::ble_npl_hw_exit_critical`]. The
/// implementation here disables all interrupts.
pub(crate) mod cs_internal {
    use core::arch::asm;
    use core::sync::atomic::{compiler_fence, AtomicBool, Ordering};

    pub static CS_FLAG: AtomicBool = AtomicBool::new(false);

    /// Returns true if active
    pub fn is_primask_active() -> bool {
        let primask: u32;
        unsafe {
            asm!("mrs {}, PRIMASK", out(reg) primask);
        }
        primask & 1 == 0
    }

    /// Safety: acquire calls must have a corresponding release, properly nested.
    pub unsafe fn acquire() -> bool {
        let active = is_primask_active();

        unsafe {
            asm!("cpsid i");
        }

        compiler_fence(Ordering::SeqCst);

        CS_FLAG.store(true, Ordering::Relaxed);

        active
    }

    /// Safety: release calls must have a corresponding acquire, properly nested.
    pub unsafe fn release(active: bool) {
        if active {
            CS_FLAG.store(false, Ordering::Relaxed);
        }

        compiler_fence(Ordering::SeqCst);

        if active {
            asm!("cpsie i");
        }
    }

    #[inline]
    pub unsafe fn with_fn<R>(f: impl FnOnce() -> R) -> R {
        let active = acquire();

        let r = f();

        release(active);

        r
    }
}

/// Critical sections for the [`critical_section`] crate. They disable all interrupts, also
/// NimBLE's, because the handlers of those use that crate too.
#[cfg(feature = "critical-section-impl")]
mod cs_impl {
    struct CriticalSection;
    critical_section::set_impl!(CriticalSection);

    unsafe impl critical_section::Impl for CriticalSection {
        unsafe fn acquire() -> u32 {
            super::cs_internal::acquire() as u32
        }

        unsafe fn release(active: u32) {
            super::cs_internal::release(active != 0);
        }
    }
}
