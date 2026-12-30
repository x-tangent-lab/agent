//! Platform-specific process supervision and non-blocking I/O for running
//! CLI programs: `pidfd` and `poll` with process groups on Linux, `kqueue` and
//! `poll` with process groups on macOS and BSDs, and Job Objects with piped
//! I/O threads on Windows.

use std::path::Path;
use std::process::Command;
use std::sync::mpsc::Sender;

use crate::{Decision, Event, Request, Session};

/// Sets the program's home folder in its environment.
pub(crate) fn set_home(command: &mut Command, home: &Path) {
    command.env("HOME", home);
    #[cfg(windows)]
    command.env("USERPROFILE", home);
}

/// Shared session state for carrier loops on every platform: dispatches
/// caller requests, tracks pending permissions and questions, and
/// auto-denies or declines anything left unanswered once the speaker leaves.
struct Bridge {
    session: Session,
    over: bool,
    asking: Vec<String>,
    questioning: Vec<String>,
}

impl Bridge {
    fn new(session: Session, interactive: bool) -> Self {
        Self {
            session,
            over: !interactive,
            asking: Vec::new(),
            questioning: Vec::new(),
        }
    }

    fn should_close_input(&self) -> bool {
        (self.over && !self.session.busy()) || self.session.done_writing()
    }

    fn handle_request(&mut self, request: Request) -> Vec<u8> {
        match request {
            Request::Message(text) => self.session.message(&text),
            Request::Send(message) => self.session.send(&message),
            Request::Answer { request, decision } => {
                self.asking.retain(|waiting| *waiting != request);
                self.session.answer(&request, decision)
            }
            Request::Reply { request, answers } => {
                self.questioning.retain(|waiting| *waiting != request);
                self.session.reply(&request, answers.as_ref())
            }
            Request::Interrupt => self.session.interrupt(),
            Request::SetModel(model) => self.session.set_model(&model),
            Request::SetEffort(effort) => self.session.set_effort(&effort),
        }
    }

    fn speaker_gone(&mut self) -> Vec<u8> {
        self.over = true;
        let mut bytes = Vec::new();
        for request in std::mem::take(&mut self.asking) {
            bytes.extend(self.session.answer(&request, Decision::Deny));
        }
        for request in std::mem::take(&mut self.questioning) {
            bytes.extend(self.session.reply(&request, None));
        }
        bytes
    }

    fn read_output(&mut self, data: &[u8], events: &Sender<Event>) -> Vec<u8> {
        let reading = self.session.read(data);
        let mut reply = reading.reply;
        for event in reading.events {
            match &event {
                Event::Permission { id, .. } if self.over => {
                    reply.extend(self.session.answer(id, Decision::Deny));
                    continue;
                }
                Event::Permission { id, .. } => self.asking.push(id.clone()),
                Event::Question { id, .. } if self.over => {
                    reply.extend(self.session.reply(id, None));
                    continue;
                }
                Event::Question { id, .. } => self.questioning.push(id.clone()),
                Event::Cancelled { request } => {
                    self.asking.retain(|waiting| waiting != request);
                    self.questioning.retain(|waiting| waiting != request);
                }
                Event::Ended(_) => {
                    self.asking.clear();
                    self.questioning.clear();
                }
                _ => {}
            }
            let _ = events.send(event);
        }
        reply
    }
}

#[cfg(unix)]
pub(crate) use unix::{DoingHandle, Stop, Wake, run_short, start_errand, start_session};
#[cfg(windows)]
pub(crate) use windows::{DoingHandle, Stop, Wake, run_short, start_errand, start_session};

#[cfg(unix)]
mod unix {
    use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read, Write, pipe};
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::thread::{self, JoinHandle};

    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};

    use super::Bridge;
    use crate::{Errand, Error, Event, Link, Outcome, Request, Session};

    /// Notifies the carrier thread that a request waits; dropping it signals
    /// that the chat has ended.
    #[derive(Debug)]
    pub(crate) struct Wake(PipeWriter);

    impl Wake {
        pub(crate) fn notify(&self) {
            // A pipe that is full already says that a request waits.
            let _ = (&self.0).write(&[0]);
        }
    }

    /// Dropping this tells the carrier thread to stop and kill the program.
    #[derive(Debug)]
    pub(crate) struct Stop {
        _pipe: PipeWriter,
    }

    /// Platform handle for an active errand.
    #[derive(Debug)]
    pub(crate) struct DoingHandle {
        shared: Arc<Mutex<Errands>>,
        group: Option<Group>,
        reader: Option<JoinHandle<()>>,
    }

    impl DoingHandle {
        pub(crate) fn code(&self, code: &str) {
            let mut shared = lock(&self.shared);
            let bytes = shared.errand.code(code);
            shared.write(&bytes);
        }

        pub(crate) fn ended(&mut self) -> Result<Outcome, Error> {
            let group = self
                .group
                .take()
                .ok_or_else(|| io::Error::other("the errand is over"))?;
            let ended = group.wait()?;
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
            lock(&self.shared).errand.outcome(ended.success())
        }
    }

    impl Drop for DoingHandle {
        fn drop(&mut self) {
            if let Some(group) = self.group.take() {
                let _ = group.end();
            }
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    #[derive(Debug)]
    struct Errands {
        errand: Errand,
        input: Option<ChildStdin>,
    }

    impl Errands {
        fn write(&mut self, bytes: &[u8]) {
            if let Some(input) = &mut self.input
                && input.write_all(bytes).is_err()
            {
                self.input = None;
            }
            if self.errand.done_writing() {
                self.input = None;
            }
        }
    }

    fn lock(shared: &Mutex<Errands>) -> MutexGuard<'_, Errands> {
        shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A file descriptor that becomes readable once a child process exits,
    /// without reaping the child so its process group id remains valid.
    struct ExitWatcher(OwnedFd);

    impl AsFd for ExitWatcher {
        fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
            self.0.as_fd()
        }
    }

    impl ExitWatcher {
        #[cfg(target_os = "linux")]
        fn open(program: &Child) -> io::Result<Self> {
            use rustix::process::{PidfdFlags, pidfd_open};
            let fd = pidfd_open(Pid::from_child(program), PidfdFlags::empty())?;
            Ok(Self(fd))
        }

        #[cfg(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        ))]
        fn open(program: &Child) -> io::Result<Self> {
            use rustix::event::kqueue::{
                self, Event as KEvent, EventFilter, EventFlags, ProcessEvents,
            };
            let kq = kqueue::kqueue()?;
            let event = KEvent::new(
                EventFilter::Proc {
                    pid: Pid::from_child(program),
                    flags: ProcessEvents::EXIT,
                },
                EventFlags::ADD | EventFlags::ONESHOT,
                core::ptr::null_mut(),
            );
            let mut empty: [KEvent; 0] = [];
            // SAFETY: `EVFILT_PROC` watches a pid rather than an open fd, and
            // `eventlist` is empty.
            match unsafe { kqueue::kevent(&kq, &[event], &mut empty, None) } {
                Ok(_) => Ok(Self(kq)),
                // The child already exited before registration: return an
                // already-closed pipe read end so `poll` wakes immediately.
                Err(Errno::SRCH) => {
                    let (read, write) = pipe()?;
                    drop(write);
                    Ok(Self(OwnedFd::from(read)))
                }
                Err(error) => Err(error.into()),
            }
        }
    }

    /// Starts the program for a session and spawns its carrier thread.
    pub(crate) fn start_session(
        mut program: Command,
        session: Session,
        unwritten: Vec<u8>,
        interactive: bool,
        asked: Receiver<Request>,
        events: Sender<Event>,
    ) -> io::Result<(Wake, Stop, JoinHandle<io::Result<ExitStatus>>)> {
        let (stopped, stop) = pipe()?;
        let (woken, wake) = pipe()?;
        never_wait(&woken)?;
        never_wait(&wake)?;
        // The thread is there before the program, so that no program is
        // ever left with nothing that carries it.
        let (give, given) = mpsc::channel::<(Carrier, Group)>();
        let carrier = thread::Builder::new()
            .name("agent run".into())
            .spawn(move || {
                // Nothing comes when the program could not be started.
                let (carrier, group) = given.recv().map_err(io::Error::other)?;
                carrier.run(group)
            })?;
        program.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut group = Group::start(&mut program)?;
        let (ended, input, output) = match watch(&mut group.program) {
            Ok(watched) => watched,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        let carried = Carrier {
            bridge: Bridge::new(session, interactive),
            ended,
            input: Some(input),
            output: Some(output),
            unwritten,
            asked: interactive.then_some((woken, asked)),
            buffer: vec![0; 64 * 1024],
            stopped,
            events,
        };
        let _ = give.send((carried, group));
        Ok((Wake(wake), Stop { _pipe: stop }, carrier))
    }

    /// Starts the program for an errand and spawns its output reader thread.
    pub(crate) fn start_errand(
        mut program: Command,
        errand: Errand,
    ) -> io::Result<(DoingHandle, Receiver<Link>)> {
        let (mut output, written) = pipe()?;
        program
            .stdin(Stdio::piped())
            .stdout(written.try_clone()?)
            .stderr(written);
        let mut group = Group::start(&mut program)?;
        // The command holds ends of the pipe, which would keep it open.
        drop(program);
        let ended = match ExitWatcher::open(&group.program).and_then(|ended| {
            never_wait(&output)?;
            Ok(ended)
        }) {
            Ok(ended) => ended,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        let input = group.program.stdin.take();
        let shared = Arc::new(Mutex::new(Errands { errand, input }));
        let opening = lock(&shared).errand.opening();
        lock(&shared).write(&opening);
        let (told, links) = mpsc::channel();
        let reading = Arc::clone(&shared);
        let reader = thread::Builder::new()
            .name("agent errand".into())
            .spawn(move || {
                let mut bytes = vec![0; 64 * 1024];
                let mut told = Some(told);
                let mut take = |output: &mut PipeReader| loop {
                    let length = match output.read(&mut bytes) {
                        Ok(length @ 1..) => length,
                        Err(error) if not_now(&error) => return true,
                        Ok(0) | Err(_) => return false,
                    };
                    let mut shared = lock(&reading);
                    shared.errand.read(&bytes[..length]);
                    shared.write(&[]);
                    if let Some(link) = shared.errand.link().filter(|_| told.is_some()) {
                        let _ = told.take().map(|told| told.send(link.clone()));
                    }
                };
                // Until the program ends, and what it wrote before is read:
                // a process it left behind may hold the pipe open, and is
                // not waited for.
                loop {
                    let mut watch = [
                        PollFd::new(&output, PollFlags::IN),
                        PollFd::new(&ended, PollFlags::IN),
                    ];
                    match poll(&mut watch, None) {
                        Err(Errno::INTR) => continue,
                        Err(_) => return,
                        Ok(_) => {}
                    }
                    let over = !watch[1].revents().is_empty();
                    if !take(&mut output) || over {
                        return;
                    }
                }
            });
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        Ok((
            DoingHandle {
                shared,
                group: Some(group),
                reader: Some(reader),
            },
            links,
        ))
    }

    /// Runs a short-lived supervised CLI command, writing `opening` to its
    /// stdin, forwarding combined stdout/stderr chunks to `on_bytes`, closing
    /// stdin once `done_initially` or `on_bytes` returns `true`, and returning
    /// whether the program exited successfully.
    pub(crate) fn run_short(
        mut program: Command,
        opening: Vec<u8>,
        done_initially: bool,
        mut on_bytes: impl FnMut(&[u8]) -> bool,
    ) -> io::Result<bool> {
        let (mut output, written) = pipe()?;
        program
            .stdin(Stdio::piped())
            .stdout(written.try_clone()?)
            .stderr(written);
        let mut group = Group::start(&mut program)?;
        drop(program);
        let ended = match ExitWatcher::open(&group.program).and_then(|ended| {
            never_wait(&output)?;
            Ok(ended)
        }) {
            Ok(ended) => ended,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        let mut input = group.program.stdin.take();
        if !opening.is_empty()
            && let Some(stdin) = &mut input
            && (stdin.write_all(&opening).is_err() || stdin.flush().is_err())
        {
            input = None;
        }
        if done_initially {
            input = None;
        }
        let mut bytes = vec![0; 64 * 1024];
        loop {
            let mut watch = [
                PollFd::new(&output, PollFlags::IN),
                PollFd::new(&ended, PollFlags::IN),
            ];
            match poll(&mut watch, None) {
                Err(Errno::INTR) => continue,
                Err(_) => break,
                Ok(_) => {}
            }
            let over = !watch[1].revents().is_empty();
            let mut open = true;
            loop {
                match output.read(&mut bytes) {
                    Ok(length @ 1..) => {
                        if on_bytes(&bytes[..length]) {
                            input = None;
                        }
                    }
                    Err(error) if not_now(&error) => break,
                    Ok(0) | Err(_) => {
                        open = false;
                        break;
                    }
                }
            }
            if !open || over {
                break;
            }
        }
        drop(input);
        let status = group.wait()?;
        Ok(status.success())
    }

    fn watch(program: &mut Child) -> io::Result<(ExitWatcher, ChildStdin, ChildStdout)> {
        let missing = || io::Error::other("the program has no pipe");
        let input = program.stdin.take().ok_or_else(missing)?;
        let output = program.stdout.take().ok_or_else(missing)?;
        never_wait(&input)?;
        never_wait(&output)?;
        let ended = ExitWatcher::open(program)?;
        Ok((ended, input, output))
    }

    /// A program in a process group of its own, with a guard that ends the
    /// group when the caller itself is gone.
    #[derive(Debug)]
    struct Group {
        program: Child,
        guard: Child,
        alive: PipeWriter,
    }

    /// What the guard of a group runs, with the number of the group.
    const GUARD: &str = "read _ && exit; kill -s KILL -- \"-$1\"";

    impl Group {
        fn start(program: &mut Command) -> io::Result<Group> {
            let mut program = program.process_group(0).spawn()?;
            let guarded = pipe().and_then(|(gone, alive)| {
                // In a group of its own too: a key that interrupts the caller
                // in a terminal must not take the guard with it.
                let guard = Command::new("/bin/sh")
                    .args(["-c", GUARD, "sh", &program.id().to_string()])
                    .stdin(gone)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn();
                let no_guard = |error: io::Error| {
                    let needed = "/bin/sh, which ends the program when its caller is gone";
                    io::Error::new(error.kind(), format!("{needed}: {error}"))
                };
                Ok((guard.map_err(no_guard)?, alive))
            });
            match guarded {
                Ok((guard, alive)) => Ok(Group {
                    program,
                    guard,
                    alive,
                }),
                Err(error) => {
                    kill_group(&program);
                    let _ = program.wait();
                    Err(error)
                }
            }
        }

        fn wait(self) -> io::Result<ExitStatus> {
            let waited = ExitWatcher::open(&self.program).and_then(|ended| {
                loop {
                    match poll(&mut [PollFd::new(&ended, PollFlags::IN)], None) {
                        Err(Errno::INTR) => {}
                        Ok(_) => return Ok(()),
                        Err(error) => return Err(error.into()),
                    }
                }
            });
            let ended = self.end();
            waited.and(ended)
        }

        fn end(mut self) -> io::Result<ExitStatus> {
            kill_group(&self.program);
            // Nothing is left for the guard to end. It is told so before the
            // program is waited for: until then, the number of the group names
            // this group and no other.
            let _ = self.alive.write_all(b"\n");
            drop(self.alive);
            let _ = self.guard.wait();
            self.program.wait()
        }
    }

    fn kill_group(program: &Child) {
        let _ = kill_process_group(Pid::from_child(program), Signal::KILL);
    }

    struct Carrier {
        bridge: Bridge,
        ended: ExitWatcher,
        input: Option<ChildStdin>,
        output: Option<ChildStdout>,
        unwritten: Vec<u8>,
        asked: Option<(PipeReader, Receiver<Request>)>,
        buffer: Vec<u8>,
        stopped: PipeReader,
        events: Sender<Event>,
    }

    #[derive(Default)]
    struct Ready {
        stopped: bool,
        ended: bool,
        asked: bool,
        input: bool,
        output: bool,
    }

    impl Carrier {
        fn run(mut self, group: Group) -> io::Result<ExitStatus> {
            self.carry();
            group.end()
        }

        fn carry(&mut self) {
            loop {
                if self.unwritten.is_empty() && self.bridge.should_close_input() {
                    self.input = None;
                }
                let ready = self.wait();
                if ready.stopped {
                    return;
                }
                if ready.asked {
                    self.hear();
                }
                if ready.input {
                    self.write();
                }
                if ready.output {
                    self.read();
                }
                if ready.ended {
                    while self.read() {}
                    return;
                }
            }
        }

        fn wait(&self) -> Ready {
            loop {
                let asked = self.asked.as_ref().map(|(woken, _)| woken.as_fd());
                let writing = self.input.as_ref().filter(|_| !self.unwritten.is_empty());
                let streams = [
                    (asked, PollFlags::IN),
                    (writing.map(AsFd::as_fd), PollFlags::OUT),
                    (self.output.as_ref().map(AsFd::as_fd), PollFlags::IN),
                ];
                let mut watch = vec![
                    PollFd::new(&self.stopped, PollFlags::IN),
                    PollFd::new(&self.ended, PollFlags::IN),
                ];
                let mut places = [None; 3];
                for (place, (stream, flags)) in places.iter_mut().zip(streams) {
                    if let Some(stream) = stream {
                        *place = Some(watch.len());
                        watch.push(PollFd::from_borrowed_fd(stream, flags));
                    }
                }
                match poll(&mut watch, None) {
                    Err(Errno::INTR) => {}
                    Ok(_) => {
                        let ready = |at: Option<usize>| {
                            at.is_some_and(|at| !watch[at].revents().is_empty())
                        };
                        return Ready {
                            stopped: ready(Some(0)),
                            ended: ready(Some(1)),
                            asked: ready(places[0]),
                            input: ready(places[1]),
                            output: ready(places[2]),
                        };
                    }
                    Err(_) => {
                        return Ready {
                            stopped: true,
                            ..Ready::default()
                        };
                    }
                }
            }
        }

        fn hear(&mut self) {
            let Some((mut woken, asked)) = self.asked.take() else {
                return;
            };
            let over = loop {
                match woken.read(&mut [0; 64]) {
                    Ok(0) => break true,
                    Ok(_) => {}
                    Err(error) if not_now(&error) => break false,
                    Err(_) => break true,
                }
            };
            for request in asked.try_iter() {
                let bytes = self.bridge.handle_request(request);
                self.give(bytes);
            }
            if over {
                let cleanup = self.bridge.speaker_gone();
                self.give(cleanup);
            } else {
                self.asked = Some((woken, asked));
            }
        }

        fn write(&mut self) {
            let Some(input) = &mut self.input else { return };
            match input.write(&self.unwritten) {
                Ok(written) => {
                    self.unwritten.drain(..written);
                }
                Err(error) if not_now(&error) => {}
                Err(_) => {
                    self.input = None;
                    self.unwritten.clear();
                }
            }
        }

        fn read(&mut self) -> bool {
            let Some(output) = &mut self.output else {
                return false;
            };
            let length = match output.read(&mut self.buffer) {
                Ok(length @ 1..) => length,
                Err(error) if not_now(&error) => return false,
                Ok(0) | Err(_) => {
                    self.output = None;
                    return false;
                }
            };
            let reply = self
                .bridge
                .read_output(&self.buffer[..length], &self.events);
            self.give(reply);
            true
        }

        fn give(&mut self, bytes: Vec<u8>) {
            if self.input.is_some() {
                self.unwritten.extend(bytes);
            }
        }
    }

    fn not_now(error: &io::Error) -> bool {
        matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
    }

    fn never_wait(end: impl AsFd) -> io::Result<()> {
        let flags = fcntl_getfl(&end)?;
        Ok(fcntl_setfl(&end, flags | OFlags::NONBLOCK)?)
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::io::{self, Read, Write, pipe};
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::thread::{self, JoinHandle};

    use super::Bridge;
    use crate::{Errand, Error, Event, Link, Outcome, Request, Session};

    type Handle = *mut c_void;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

    #[repr(C)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(
            job: Handle,
            class: u32,
            info: *const c_void,
            length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    #[derive(Debug)]
    struct Job(Handle);

    // SAFETY: Windows Job Object handles can be moved across threads.
    unsafe impl Send for Job {}

    impl Job {
        fn create() -> io::Result<Self> {
            // SAFETY: Creating an anonymous job object and configuring
            // `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` ensures the OS terminates
            // the entire process tree if the caller exits or crashes.
            unsafe {
                let handle = CreateJobObjectW(core::ptr::null_mut(), core::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let mut info: JobObjectExtendedLimitInformation = zeroed();
                info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    (&raw const info).cast(),
                    size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
                if ok == 0 {
                    let error = io::Error::last_os_error();
                    CloseHandle(handle);
                    return Err(error);
                }
                Ok(Self(handle))
            }
        }

        fn assign(&self, child: &Child) -> io::Result<()> {
            // SAFETY: `child` holds a valid process handle.
            let ok = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle().cast()) };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        fn terminate(&self) {
            // SAFETY: `self.0` is an open job handle owned by `Self`.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: `self.0` is closed once on drop.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    #[derive(Debug)]
    struct Group {
        program: Child,
        job: Job,
    }

    impl Group {
        fn start(program: &mut Command) -> io::Result<Group> {
            let job = Job::create()?;
            let mut child = program.spawn()?;
            if let Err(error) = job.assign(&child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok(Group {
                program: child,
                job,
            })
        }

        fn wait(mut self) -> io::Result<ExitStatus> {
            let status = self.program.wait()?;
            self.job.terminate();
            Ok(status)
        }

        fn end(mut self) -> io::Result<ExitStatus> {
            self.job.terminate();
            self.program.wait()
        }
    }

    enum Signal {
        Wake,
        SpeakerGone,
        Output(Vec<u8>),
        OutputClosed,
        Exited(io::Result<ExitStatus>),
        Stop,
    }

    #[derive(Debug)]
    pub(crate) struct Wake(Sender<Signal>);

    impl Wake {
        pub(crate) fn notify(&self) {
            let _ = self.0.send(Signal::Wake);
        }
    }

    impl Drop for Wake {
        fn drop(&mut self) {
            let _ = self.0.send(Signal::SpeakerGone);
        }
    }

    #[derive(Debug)]
    pub(crate) struct Stop(Sender<Signal>);

    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.send(Signal::Stop);
        }
    }

    pub(crate) fn start_session(
        mut program: Command,
        session: Session,
        unwritten: Vec<u8>,
        interactive: bool,
        asked: Receiver<Request>,
        events: Sender<Event>,
    ) -> io::Result<(Wake, Stop, JoinHandle<io::Result<ExitStatus>>)> {
        program.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut group = Group::start(&mut program)?;
        let missing = || io::Error::other("the program has no pipe");
        let Some(mut input) = group.program.stdin.take() else {
            let _ = group.end();
            return Err(missing());
        };
        let Some(mut output) = group.program.stdout.take() else {
            let _ = group.end();
            return Err(missing());
        };

        let (sig_tx, sig_rx) = mpsc::channel();
        let (write_tx, write_rx) = mpsc::channel::<Vec<u8>>();
        if !unwritten.is_empty() {
            let _ = write_tx.send(unwritten);
        }

        let out_tx = sig_tx.clone();
        let stdout_thread =
            match thread::Builder::new()
                .name("agent stdout".into())
                .spawn(move || {
                    let mut buf = vec![0; 64 * 1024];
                    loop {
                        match output.read(&mut buf) {
                            Ok(n @ 1..) => {
                                if out_tx.send(Signal::Output(buf[..n].to_vec())).is_err() {
                                    break;
                                }
                            }
                            Ok(0) | Err(_) => {
                                let _ = out_tx.send(Signal::OutputClosed);
                                break;
                            }
                        }
                    }
                }) {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = group.end();
                    return Err(error);
                }
            };

        let stdin_thread =
            match thread::Builder::new()
                .name("agent stdin".into())
                .spawn(move || {
                    for bytes in write_rx {
                        if input.write_all(&bytes).is_err() {
                            break;
                        }
                    }
                }) {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = group.end();
                    drop(write_tx);
                    let _ = stdout_thread.join();
                    return Err(error);
                }
            };

        let Group { mut program, job } = group;
        let exit_tx = sig_tx.clone();
        let exit_thread = match thread::Builder::new()
            .name("agent exit".into())
            .spawn(move || {
                let status = program.wait();
                let _ = exit_tx.send(Signal::Exited(status));
            }) {
            Ok(handle) => handle,
            Err(error) => {
                job.terminate();
                drop(write_tx);
                let _ = stdout_thread.join();
                let _ = stdin_thread.join();
                return Err(error);
            }
        };

        let wake = Wake(sig_tx.clone());
        let stop = Stop(sig_tx);
        let carrier = thread::Builder::new()
            .name("agent run".into())
            .spawn(move || {
                let mut writer = Some(write_tx);
                let mut bridge = Bridge::new(session, interactive);
                let mut output_closed = false;
                let mut exit_status: Option<io::Result<ExitStatus>> = None;
                let send = |writer: &Option<Sender<Vec<u8>>>, bytes: Vec<u8>| {
                    if !bytes.is_empty()
                        && let Some(tx) = writer
                    {
                        let _ = tx.send(bytes);
                    }
                };
                loop {
                    if bridge.should_close_input() {
                        writer = None;
                    }
                    let Ok(signal) = sig_rx.recv() else {
                        break;
                    };
                    match signal {
                        Signal::Stop => break,
                        Signal::Wake => {
                            if interactive {
                                for request in asked.try_iter() {
                                    send(&writer, bridge.handle_request(request));
                                }
                            }
                        }
                        Signal::SpeakerGone => {
                            if interactive {
                                for request in asked.try_iter() {
                                    send(&writer, bridge.handle_request(request));
                                }
                                send(&writer, bridge.speaker_gone());
                            }
                        }
                        Signal::Output(bytes) => {
                            send(&writer, bridge.read_output(&bytes, &events));
                        }
                        Signal::OutputClosed => {
                            output_closed = true;
                            if exit_status.is_some() {
                                break;
                            }
                        }
                        Signal::Exited(status) => {
                            exit_status = Some(status);
                            writer = None;
                            // The main process has already exited and been
                            // reaped; terminate the job so any descendant
                            // holding stdout open is killed while buffered
                            // output finishes draining.
                            job.terminate();
                            if output_closed {
                                break;
                            }
                        }
                    }
                }
                drop(writer);
                job.terminate();
                let _ = stdout_thread.join();
                let _ = stdin_thread.join();
                let _ = exit_thread.join();
                if let Some(status) = exit_status {
                    return status;
                }
                while let Ok(signal) = sig_rx.try_recv() {
                    if let Signal::Exited(status) = signal {
                        return status;
                    }
                }
                Err(io::Error::other("the program exit status was lost"))
            })?;
        Ok((wake, stop, carrier))
    }

    #[derive(Debug)]
    pub(crate) struct DoingHandle {
        shared: Arc<Mutex<Errands>>,
        group: Option<Group>,
        reader: Option<JoinHandle<()>>,
    }

    #[derive(Debug)]
    struct Errands {
        errand: Errand,
        input: Option<ChildStdin>,
    }

    impl Errands {
        fn write(&mut self, bytes: &[u8]) {
            if let Some(input) = &mut self.input
                && input.write_all(bytes).is_err()
            {
                self.input = None;
            }
            if self.errand.done_writing() {
                self.input = None;
            }
        }
    }

    fn lock(shared: &Mutex<Errands>) -> MutexGuard<'_, Errands> {
        shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl DoingHandle {
        pub(crate) fn code(&self, code: &str) {
            let mut shared = lock(&self.shared);
            let bytes = shared.errand.code(code);
            shared.write(&bytes);
        }

        pub(crate) fn ended(&mut self) -> Result<Outcome, Error> {
            let group = self
                .group
                .take()
                .ok_or_else(|| io::Error::other("the errand is over"))?;
            let ended = group.wait()?;
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
            lock(&self.shared).errand.outcome(ended.success())
        }
    }

    impl Drop for DoingHandle {
        fn drop(&mut self) {
            if let Some(group) = self.group.take() {
                let _ = group.end();
            }
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    pub(crate) fn start_errand(
        mut program: Command,
        errand: Errand,
    ) -> io::Result<(DoingHandle, Receiver<Link>)> {
        let (mut output, written) = pipe()?;
        program
            .stdin(Stdio::piped())
            .stdout(written.try_clone()?)
            .stderr(written);
        let mut group = Group::start(&mut program)?;
        drop(program);
        let input = group.program.stdin.take();
        let shared = Arc::new(Mutex::new(Errands { errand, input }));
        let opening = lock(&shared).errand.opening();
        lock(&shared).write(&opening);
        let (told, links) = mpsc::channel();
        let reading = Arc::clone(&shared);
        let reader = thread::Builder::new()
            .name("agent errand".into())
            .spawn(move || {
                let mut bytes = vec![0; 64 * 1024];
                let mut told = Some(told);
                loop {
                    let length = match output.read(&mut bytes) {
                        Ok(length @ 1..) => length,
                        Ok(0) | Err(_) => return,
                    };
                    let mut shared = lock(&reading);
                    shared.errand.read(&bytes[..length]);
                    shared.write(&[]);
                    if let Some(link) = shared.errand.link().filter(|_| told.is_some()) {
                        let _ = told.take().map(|told| told.send(link.clone()));
                    }
                }
            })?;
        Ok((
            DoingHandle {
                shared,
                group: Some(group),
                reader: Some(reader),
            },
            links,
        ))
    }

    pub(crate) fn run_short(
        mut program: Command,
        opening: Vec<u8>,
        done_initially: bool,
        mut on_bytes: impl FnMut(&[u8]) -> bool + Send,
    ) -> io::Result<bool> {
        let (mut output, written) = pipe()?;
        program
            .stdin(Stdio::piped())
            .stdout(written.try_clone()?)
            .stderr(written);
        let mut group = Group::start(&mut program)?;
        drop(program);
        let mut input = group.program.stdin.take();
        if !opening.is_empty()
            && let Some(stdin) = &mut input
            && (stdin.write_all(&opening).is_err() || stdin.flush().is_err())
        {
            input = None;
        }
        if done_initially {
            input = None;
        }
        let status = thread::scope(|scope| {
            scope.spawn(move || {
                let mut bytes = vec![0; 64 * 1024];
                loop {
                    match output.read(&mut bytes) {
                        Ok(length @ 1..) => {
                            if on_bytes(&bytes[..length]) {
                                input = None;
                            }
                        }
                        Ok(0) | Err(_) => break,
                    }
                }
                drop(input);
            });
            group.wait()
        })?;
        Ok(status.success())
    }
}
