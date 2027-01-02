// https://docs.kernel.org/userspace-api/seccomp_filter.html
// https://raw.githubusercontent.com/chromium/chromium/main/sandbox/linux/seccomp-bpf-helpers/baseline_policy.cc
// https://raw.githubusercontent.com/chromium/chromium/main/sandbox/policy/linux/bpf_renderer_policy_linux.cc

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};
use std::collections::BTreeMap;
use std::io;

#[cfg(target_arch = "x86_64")]
const X32_SYSCALL_BIT: i64 = 0x4000_0000;

const CLONE_THREAD: u64 = 0x0001_0000;
const CLONE_NAMESPACE_MASK: u64 = 0x0002_0000
    | 0x0200_0000
    | 0x0400_0000
    | 0x0800_0000
    | 0x1000_0000
    | 0x2000_0000
    | 0x4000_0000
    | 0x0000_0080;

// https://raw.githubusercontent.com/torvalds/linux/master/include/uapi/asm-generic/unistd.h — libc's Android bindings omit these arm64 generic numbers; the kernel ABI is shared.
#[cfg(all(target_os = "android", target_arch = "aarch64"))]
mod sysno {
    pub(super) const SYS_FSTAT: i64 = 80;
    pub(super) const SYS_FSTATFS: i64 = 44;
    pub(super) const SYS_FTRUNCATE: i64 = 46;
    pub(super) const SYS_NEWFSTATAT: i64 = 79;
    pub(super) const SYS_RSEQ: i64 = 293;
    pub(super) const SYS_SENDFILE: i64 = 71;
}

#[cfg(not(all(target_os = "android", target_arch = "aarch64")))]
mod sysno {
    pub(super) use libc::{
        SYS_fstat as SYS_FSTAT, SYS_fstatfs as SYS_FSTATFS, SYS_ftruncate as SYS_FTRUNCATE,
        SYS_newfstatat as SYS_NEWFSTATAT, SYS_rseq as SYS_RSEQ, SYS_sendfile as SYS_SENDFILE,
    };
}

pub(super) fn engage() -> io::Result<()> {
    let Ok(arch) = TargetArch::try_from(std::env::consts::ARCH) else {
        #[cfg(target_os = "android")]
        {
            logging::debug!(
                target: "sandbox",
                "seccomp unsupported on arch {}",
                std::env::consts::ARCH
            );
            return Ok(());
        }
        #[cfg(not(target_os = "android"))]
        {
            return Err(io::Error::other(format!(
                "seccomp unsupported on arch {}",
                std::env::consts::ARCH
            )));
        }
    };
    for program in &programs(arch)? {
        match seccompiler::apply_filter_all_threads(program) {
            Ok(()) => {}
            #[cfg(target_os = "android")]
            Err(seccompiler::Error::Seccomp(error))
                if error.raw_os_error() == Some(libc::ENOSYS) =>
            {
                logging::debug!(
                    target: "sandbox",
                    "seccomp not supported by host kernel"
                );
                return Ok(());
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    Ok(())
}

fn programs(arch: TargetArch) -> io::Result<[BpfProgram; 2]> {
    Ok([
        build_clone3_fallback_program(arch)?,
        build_seccomp_program(arch)?,
    ])
}

// https://raw.githubusercontent.com/chromium/chromium/main/sandbox/linux/seccomp-bpf-helpers/baseline_policy.cc
fn build_clone3_fallback_program(arch: TargetArch) -> io::Result<BpfProgram> {
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    rules.insert(libc::SYS_clone3, Vec::new());
    #[cfg(target_arch = "x86_64")]
    rules.insert(libc::SYS_clone3 | X32_SYSCALL_BIT, Vec::new());
    let enosys = u32::try_from(libc::ENOSYS).unwrap_or(38);
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(enosys),
        arch,
    )
    .map_err(io::Error::other)?;
    filter.try_into().map_err(io::Error::other)
}

// https://raw.githubusercontent.com/chromium/chromium/main/sandbox/policy/linux/bpf_renderer_policy_linux.cc
fn build_seccomp_program(arch: TargetArch) -> io::Result<BpfProgram> {
    let rules = seccomp_allow_map()?;
    let eperm = u32::try_from(libc::EPERM).unwrap_or(1);
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Errno(eperm),
        SeccompAction::Allow,
        arch,
    )
    .map_err(io::Error::other)?;
    filter.try_into().map_err(io::Error::other)
}

fn seccomp_allow_map() -> io::Result<BTreeMap<i64, Vec<SeccompRule>>> {
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    for syscall in allowed_syscalls() {
        rules.insert(syscall, Vec::new());
    }
    rules.insert(libc::SYS_clone3, Vec::new());
    rules.insert(libc::SYS_clone, clone_allow_rules()?);
    rules.insert(libc::SYS_prctl, prctl_allow_rules()?);
    rules.insert(libc::SYS_socket, socket_allow_rules()?);
    Ok(rules)
}

fn clone_allow_rules() -> io::Result<Vec<SeccompRule>> {
    let is_thread = SeccompCondition::new(
        0,
        SeccompCmpArgLen::Qword,
        SeccompCmpOp::MaskedEq(CLONE_THREAD),
        CLONE_THREAD,
    )
    .map_err(io::Error::other)?;
    let no_namespaces = SeccompCondition::new(
        0,
        SeccompCmpArgLen::Qword,
        SeccompCmpOp::MaskedEq(CLONE_NAMESPACE_MASK),
        0,
    )
    .map_err(io::Error::other)?;
    Ok(vec![
        SeccompRule::new(vec![is_thread, no_namespaces]).map_err(io::Error::other)?,
    ])
}

// https://android.googlesource.com/platform/system/netd/+/refs/heads/main/client/NetdClient.cpp — Android resolves names over the Unix socket /dev/socket/dnsproxyd.
#[cfg(target_os = "android")]
const RESOLVER_SOCKETS: &[i32] = &[libc::AF_UNIX];
#[cfg(not(target_os = "android"))]
const RESOLVER_SOCKETS: &[i32] = &[];

// https://man7.org/linux/man-pages/man7/netlink.7.html — glibc's getaddrinfo lists the host's addresses over NETLINK_ROUTE; Unix sockets stay closed because the user's session bus and container daemons answer on them.
fn socket_allow_rules() -> io::Result<Vec<SeccompRule>> {
    let argument = |index, value: i32| {
        SeccompCondition::new(
            index,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Eq,
            u64::from(value.unsigned_abs()),
        )
        .map_err(io::Error::other)
    };
    let mut rules = vec![vec![
        argument(0, libc::AF_NETLINK)?,
        argument(2, libc::NETLINK_ROUTE)?,
    ]];
    for family in [libc::AF_INET, libc::AF_INET6]
        .iter()
        .chain(RESOLVER_SOCKETS)
    {
        rules.push(vec![argument(0, *family)?]);
    }
    rules
        .into_iter()
        .map(|conditions| SeccompRule::new(conditions).map_err(io::Error::other))
        .collect()
}

fn prctl_allow_rules() -> io::Result<Vec<SeccompRule>> {
    let mut rules = Vec::with_capacity(2);
    for option in [libc::PR_SET_NAME, libc::PR_GET_NAME] {
        let cond = SeccompCondition::new(
            0,
            SeccompCmpArgLen::Qword,
            SeccompCmpOp::Eq,
            u64::try_from(option).unwrap_or(0),
        )
        .map_err(io::Error::other)?;
        rules.push(SeccompRule::new(vec![cond]).map_err(io::Error::other)?);
    }
    Ok(rules)
}

const ALLOWED_SYSCALLS: &[i64] = &[
    libc::SYS_brk,
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mprotect,
    libc::SYS_madvise,
    libc::SYS_mremap,
    libc::SYS_mlock,
    libc::SYS_munlock,
    libc::SYS_futex,
    libc::SYS_set_robust_list,
    libc::SYS_get_robust_list,
    sysno::SYS_RSEQ,
    libc::SYS_sched_yield,
    libc::SYS_sched_getaffinity,
    libc::SYS_sched_getparam,
    libc::SYS_sched_getscheduler,
    libc::SYS_sched_setscheduler,
    libc::SYS_gettid,
    libc::SYS_getpid,
    libc::SYS_getppid,
    libc::SYS_getuid,
    libc::SYS_geteuid,
    libc::SYS_getgid,
    libc::SYS_getegid,
    libc::SYS_set_tid_address,
    libc::SYS_prlimit64,
    libc::SYS_getrusage,
    libc::SYS_membarrier,
    libc::SYS_tgkill,
    libc::SYS_tkill,
    libc::SYS_exit,
    libc::SYS_exit_group,
    libc::SYS_clock_gettime,
    libc::SYS_clock_getres,
    libc::SYS_clock_nanosleep,
    libc::SYS_nanosleep,
    libc::SYS_gettimeofday,
    libc::SYS_getrandom,
    libc::SYS_times,
    libc::SYS_rt_sigaction,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_restart_syscall,
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_readv,
    libc::SYS_writev,
    libc::SYS_pread64,
    libc::SYS_pwrite64,
    libc::SYS_close,
    libc::SYS_close_range,
    libc::SYS_lseek,
    sysno::SYS_FSTAT,
    sysno::SYS_NEWFSTATAT,
    libc::SYS_statx,
    sysno::SYS_FSTATFS,
    libc::SYS_getdents64,
    libc::SYS_openat,
    libc::SYS_readlinkat,
    libc::SYS_faccessat,
    libc::SYS_faccessat2,
    libc::SYS_fcntl,
    libc::SYS_dup,
    libc::SYS_dup3,
    libc::SYS_pipe2,
    libc::SYS_eventfd2,
    libc::SYS_epoll_create1,
    libc::SYS_epoll_ctl,
    libc::SYS_epoll_pwait,
    libc::SYS_epoll_pwait2,
    libc::SYS_ppoll,
    libc::SYS_pselect6,
    libc::SYS_ioctl,
    libc::SYS_recvfrom,
    libc::SYS_recvmsg,
    libc::SYS_sendto,
    libc::SYS_sendmsg,
    libc::SYS_shutdown,
    libc::SYS_getsockopt,
    libc::SYS_setsockopt,
    libc::SYS_getsockname,
    libc::SYS_getpeername,
    libc::SYS_socketpair,
    libc::SYS_connect,
    libc::SYS_bind,
    libc::SYS_listen,
    libc::SYS_accept4,
    libc::SYS_recvmmsg,
    libc::SYS_sendmmsg,
    libc::SYS_mkdirat,
    libc::SYS_unlinkat,
    libc::SYS_renameat2,
    libc::SYS_linkat,
    libc::SYS_symlinkat,
    sysno::SYS_FTRUNCATE,
    libc::SYS_fallocate,
    libc::SYS_flock,
    libc::SYS_fchmod,
    libc::SYS_fchmodat,
    libc::SYS_utimensat,
    libc::SYS_msync,
    libc::SYS_copy_file_range,
    sysno::SYS_SENDFILE,
    libc::SYS_fsync,
    libc::SYS_fdatasync,
    libc::SYS_getcwd,
    libc::SYS_uname,
    libc::SYS_sysinfo,
];

#[cfg(target_arch = "x86_64")]
const ARCH_ALLOWED_SYSCALLS: &[i64] = &[
    libc::SYS_open,
    libc::SYS_mkdir,
    libc::SYS_rmdir,
    libc::SYS_unlink,
    libc::SYS_rename,
    libc::SYS_renameat,
    libc::SYS_link,
    libc::SYS_symlink,
    libc::SYS_chmod,
    libc::SYS_stat,
    libc::SYS_lstat,
    libc::SYS_access,
    libc::SYS_readlink,
    libc::SYS_dup2,
    libc::SYS_pipe,
    libc::SYS_poll,
    libc::SYS_select,
    libc::SYS_epoll_create,
    libc::SYS_epoll_wait,
    libc::SYS_eventfd,
    libc::SYS_arch_prctl,
    libc::SYS_time,
    libc::SYS_getdents,
    libc::SYS_getrlimit,
];

#[cfg(not(target_arch = "x86_64"))]
const ARCH_ALLOWED_SYSCALLS: &[i64] = &[];

fn allowed_syscalls() -> Vec<i64> {
    let mut syscalls = ALLOWED_SYSCALLS.to_vec();
    syscalls.extend_from_slice(ARCH_ALLOWED_SYSCALLS);
    syscalls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_keeps_threads_files_and_tcp_and_refuses_programs_and_unix_sockets() {
        std::thread::spawn(|| {
            let arch = TargetArch::try_from(std::env::consts::ARCH).expect("supported arch");
            for program in programs(arch).expect("filters build") {
                seccompiler::apply_filter(&program).expect("filter applies to this thread");
            }
            assert_eq!(std::thread::spawn(|| 42).join().expect("thread runs"), 42);
            std::fs::read("/proc/self/stat").expect("files stay open to the browser");
            std::net::TcpListener::bind("127.0.0.1:0").expect("tcp stays open to the browser");
            let exec = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("true")
                .status()
                .expect_err("starting a program must fail");
            assert_eq!(exec.kind(), io::ErrorKind::PermissionDenied);
            let unix = std::os::unix::net::UnixStream::connect("/nonexistent")
                .expect_err("unix sockets must fail");
            assert_eq!(unix.kind(), io::ErrorKind::PermissionDenied);
        })
        .join()
        .expect("sandboxed thread");
    }
}
