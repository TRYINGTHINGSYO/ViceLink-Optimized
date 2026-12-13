// SPDX-License-Identifier: GPL-3.0-or-later
//! Wait for incoming UDP and outbound work together, without a polling tick or a lost notify.
use std::net::UdpSocket;
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::WAIT_FAILED;
use windows_sys::Win32::Networking::WinSock::{
    FD_READ, WSAEnumNetworkEvents, WSAEventSelect, WSANETWORKEVENTS,
};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

pub(super) struct Wake(OwnedHandle);

impl Wake {
    pub fn new(manual: bool) -> Option<Self> {
        // SAFETY: unnamed event with default security, private ownership through OwnedHandle.
        let h = unsafe { CreateEventW(std::ptr::null(), manual as i32, 0, std::ptr::null()) };
        if h.is_null() {
            None
        } else {
            Some(Self(unsafe { OwnedHandle::from_raw_handle(h) }))
        }
    }

    pub fn signal(&self) {
        // SAFETY: the handle remains owned by the shared queue through this call.
        unsafe {
            SetEvent(self.0.as_raw_handle());
        }
    }

    pub fn attach(sock: &UdpSocket) -> Option<Self> {
        let event = Self::new(true)?;
        // SAFETY: the network worker owns both resources; the socket is dropped first.
        let ok = unsafe {
            WSAEventSelect(
                sock.as_raw_socket() as usize,
                event.0.as_raw_handle() as isize,
                FD_READ as i32,
            )
        };
        (ok == 0).then_some(event)
    }

    pub fn wait(&self, sock: &UdpSocket, work: &Self) -> bool {
        let handles = [self.0.as_raw_handle(), work.0.as_raw_handle()];
        // SAFETY: both handles are live. Winsock atomically consumes its own signal.
        // A finite timeout bounds maintenance, shutdown and voice polling.
        unsafe {
            let result = WaitForMultipleObjects(2, handles.as_ptr(), 0, 4);
            if result == 0 {
                let mut events = WSANETWORKEVENTS::default();
                return WSAEnumNetworkEvents(
                    sock.as_raw_socket() as usize,
                    handles[0] as isize,
                    &mut events,
                ) == 0;
            }
            result != WAIT_FAILED
        }
    }
}
