use crate::generation::{enter, CodeLease};
use crate::{
    ActivityHandle, ActivityVTable, HandlerHeader, HostWaker, RunStatus, ServiceError,
    ACTIVITY_ABI_VERSION,
};
use std::ffi::c_void;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

pub const MAX_MANAGED_ACTIVITIES: usize = 64;

/// Adapter for a child join handle or an external callback registration.
///
/// # Safety
/// Own all data used outside the root; never borrow its future/stack. Dropping
/// before first poll must be safe (including rejected registration). After any
/// Ready result, the operation must be quiescent: no callback is executing or can
/// start, and all child threads/tasks have returned/joined. An unregister failure
/// without that proof must remain Pending, not Ready(Err). Destruction after
/// quiescence must be safe and must not unwind. All methods run on the owner thread;
/// external callers need their own synchronization and may not use thread-bound SDK state.
pub unsafe trait ManagedActivity: 'static {
    fn request_stop(self: Pin<&mut Self>) -> Result<(), ServiceError>;
    fn poll_join(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), ServiceError>>;
}

/// Cooperative cancellation for a locally polled child. Not a thread/spawn API.
///
/// ```compile_fail
/// fn require_send<T: Send>() {}
/// require_send::<reknot::ChildStop>();
/// ```
#[derive(Clone, Default)]
pub struct ChildStop(Rc<crate::CancellationToken>);
impl ChildStop {
    pub fn is_requested(&self) -> bool {
        self.0.is_cancelled()
    }
    /// Each wait has its own notification registration, released on completion
    /// or Drop. Cloned tokens may be awaited concurrently by local futures.
    pub async fn cancelled(&self) {
        self.0.cancelled().await;
    }
    fn stop(&self) {
        self.0.cancel();
    }
}

type ChildFuture = Pin<Box<dyn Future<Output = Result<(), ServiceError>>>>;
pub(crate) struct Child {
    pub stop: ChildStop,
    pub future: Option<ChildFuture>,
}
// A 'static local future owns its state. A panic is terminal only after destroying it.
unsafe impl ManagedActivity for Child {
    fn request_stop(self: Pin<&mut Self>) -> Result<(), ServiceError> {
        self.stop.stop();
        Ok(())
    }
    fn poll_join(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), ServiceError>> {
        let result =
            crate::task::catch_callback(|| self.future.as_mut().unwrap().as_mut().poll(cx))
                .unwrap_or(Poll::Ready(Err(ServiceError::PANICKED)));
        if result.is_ready() {
            self.future = None;
        }
        result
    }
}

struct Adapter<T> {
    activity: Pin<Box<T>>,
    poisoned: bool,
}
pub(crate) fn register<T: ManagedActivity>(
    activity: T,
    register: impl FnOnce(ActivityHandle) -> u32,
) -> Result<u32, ()> {
    let data = Box::into_raw(Box::new(Adapter {
        activity: Box::pin(activity),
        poisoned: false,
    }));
    let status = register(ActivityHandle {
        data: data.cast(),
        vtable: &Adapter::<T>::VTABLE,
    });
    if status != 0 {
        // The host left ownership with the SDK. An unstarted safe child's
        // captured values may have a panicking Drop, so destroy it locally.
        crate::task::catch_callback(|| unsafe { drop(Box::from_raw(data)) })?;
    }
    Ok(status)
}
impl<T: ManagedActivity> Adapter<T> {
    const VTABLE: ActivityVTable = ActivityVTable {
        header: HandlerHeader {
            abi_version: ACTIVITY_ABI_VERSION,
            struct_size: std::mem::size_of::<ActivityVTable>() as u32,
        },
        request_stop: stop::<T>,
        poll_join: join::<T>,
        destroy: destroy::<T>,
    };
}
unsafe extern "C" fn stop<T: ManagedActivity>(data: *mut c_void) -> u32 {
    let adapter = &mut *data.cast::<Adapter<T>>();
    if adapter.poisoned {
        return ServiceError::PANICKED.0;
    }
    match crate::task::catch_callback(|| adapter.activity.as_mut().request_stop()) {
        Ok(Ok(())) => 0,
        Ok(Err(error)) => error.0,
        Err(_) => {
            adapter.poisoned = true;
            ServiceError::PANICKED.0
        }
    }
}
unsafe extern "C" fn join<T: ManagedActivity>(
    data: *mut c_void,
    waker: *const HostWaker,
) -> RunStatus {
    let adapter = &mut *data.cast::<Adapter<T>>();
    if adapter.poisoned {
        return RunStatus::Pending;
    }
    // The existing bridge installs the host Waker and catches Rust unwinding.
    // A panic in an unsafe external adapter does not certify quiescence: poison
    // and retain it rather than return terminal Error or poll an invalid future again.
    let future = std::future::poll_fn(|cx| {
        match crate::task::catch_callback(|| adapter.activity.as_mut().poll_join(cx)) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(Ok(()))) => Poll::Ready(RunStatus::Done),
            Ok(Poll::Ready(Err(_))) => Poll::Ready(RunStatus::Error),
            Err(_) => {
                adapter.poisoned = true;
                Poll::Pending
            }
        }
    });
    crate::task::poll_result_future(std::pin::pin!(future), waker)
}
unsafe extern "C" fn destroy<T: ManagedActivity>(data: *mut c_void) {
    drop(Box::from_raw(data.cast::<Adapter<T>>()));
}

pub(crate) struct Entry {
    raw: ActivityHandle,
    stopped: bool,
    joined: bool,
    lease: Option<CodeLease>,
}
impl Entry {
    pub unsafe fn new(raw: ActivityHandle, lease: Option<CodeLease>) -> Result<Self, ServiceError> {
        if raw.data.is_null() || raw.vtable.is_null() {
            return Err(ServiceError::INVALID_ARGUMENT);
        }
        let header = raw.vtable.cast::<HandlerHeader>().read();
        if header.abi_version != ACTIVITY_ABI_VERSION
            || header.struct_size < std::mem::size_of::<ActivityVTable>() as u32
        {
            return Err(ServiceError::CONTRACT_MISMATCH);
        }
        #[cfg(feature = "jit")]
        if let Some(c) = lease.as_ref().and_then(|l| l.jit.as_ref()) {
            c.activity(1);
        }
        Ok(Self {
            raw,
            stopped: false,
            joined: false,
            lease,
        })
    }
    pub fn poll(&mut self, stopping: bool, waker: &HostWaker) -> (bool, Option<ServiceError>) {
        let _call = enter(&self.lease);
        let mut error = None;
        if stopping && !self.stopped {
            let result = unsafe { ((*self.raw.vtable).request_stop)(self.raw.data) };
            if result == 0 {
                self.stopped = true;
            } else {
                error = Some(ServiceError(result));
            }
        }
        let result = unsafe { ((*self.raw.vtable).poll_join)(self.raw.data, waker) };
        self.joined = result != RunStatus::Pending;
        if result == RunStatus::Error {
            error = Some(ServiceError::FAILED);
        }
        (self.joined, error)
    }
}
impl Drop for Entry {
    fn drop(&mut self) {
        if self.joined {
            let _call = enter(&self.lease);
            unsafe { ((*self.raw.vtable).destroy)(self.raw.data) };
            #[cfg(feature = "jit")]
            if let Some(c) = self.lease.as_ref().and_then(|l| l.jit.as_ref()) {
                c.activity(-1);
            }
        } else {
            #[cfg(feature = "jit")]
            if let Some(c) = self.lease.as_ref().and_then(|l| l.jit.as_ref()) {
                c.pin(crate::jit::CoffRetentionReason::ActivityAbandoned);
            }
            // Abandonment/thread exit cannot asynchronously join. Keep the raw owner
            // AND code lease alive; freeing external callback state here would be unsafe.
            std::mem::forget(self.lease.take());
        }
    }
}
