use sha2::{Digest, Sha256};
use std::{
    collections::hash_map::RandomState,
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    hash::{BuildHasher, Hash, Hasher},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::command::{self, CommandInvocation};

#[cfg(unix)]
use std::os::unix::{fs::OpenOptionsExt, process::CommandExt};

static NEXT_TEMPORARY_FILE: AtomicU64 = AtomicU64::new(0);
const TEMPORARY_FILE_ATTEMPTS: usize = 16;

#[derive(Debug)]
pub(crate) struct LocalEnvironment {
    working_directory: PathBuf,
    process_environment: Vec<(OsString, OsString)>,
    temporary_directory: PathBuf,
}

#[derive(Debug)]
pub(crate) enum LocalDirectoryError {
    HomeUnavailable,
    Io(io::Error),
}

#[derive(Debug)]
pub(crate) struct EditTemporaryFileError {
    pub(crate) path: Option<PathBuf>,
    pub(crate) source: io::Error,
}

impl From<io::Error> for LocalDirectoryError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl LocalEnvironment {
    pub(crate) fn from_process() -> io::Result<Self> {
        Ok(Self::new(env::current_dir()?, env::vars_os().collect()))
    }

    fn new(working_directory: PathBuf, process_environment: Vec<(OsString, OsString)>) -> Self {
        Self {
            working_directory,
            process_environment,
            temporary_directory: env::temp_dir(),
        }
    }

    pub(crate) fn working_directory(&self) -> &Path {
        &self.working_directory
    }

    pub(crate) fn temporary_directory(&self) -> &Path {
        &self.temporary_directory
    }

    pub(crate) fn resolve_path(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_owned()
        } else {
            self.working_directory.join(path)
        }
    }

    pub(crate) fn change_directory(
        &mut self,
        directory: Option<&str>,
    ) -> Result<(), LocalDirectoryError> {
        let target = match directory {
            Some(directory) => PathBuf::from(directory),
            None => self
                .environment_value("HOME")
                .map(PathBuf::from)
                .ok_or(LocalDirectoryError::HomeUnavailable)?,
        };
        let target = if target.is_absolute() {
            target
        } else {
            self.working_directory.join(target)
        };
        let metadata = fs::metadata(&target)?;
        if !metadata.is_dir() {
            return Err(LocalDirectoryError::Io(io::Error::new(
                io::ErrorKind::NotADirectory,
                "Not a directory",
            )));
        }
        self.working_directory = fs::canonicalize(target)?;
        Ok(())
    }

    pub(crate) fn environment_value(&self, name: &str) -> Option<&OsStr> {
        self.process_environment
            .iter()
            .find(|(key, _)| key == OsStr::new(name))
            .map(|(_, value)| value.as_os_str())
    }

    pub(crate) fn run_ls(&self, arguments: &[String]) -> io::Result<ExitStatus> {
        let mut command = Command::new("ls");
        #[cfg(unix)]
        command.arg0("lls");
        command.args(arguments);
        self.apply_process_environment(&mut command);
        command.status()
    }

    pub(crate) fn pager_command(&self, configured: Option<&str>) -> String {
        configured
            .map(str::to_owned)
            .or_else(|| {
                self.environment_value("PAGER")
                    .and_then(OsStr::to_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(default_pager)
    }

    pub(crate) fn editor_command(&self, configured: Option<&str>) -> String {
        configured
            .map(str::to_owned)
            .or_else(|| {
                self.environment_value("EDITOR")
                    .and_then(OsStr::to_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "vi".to_owned())
    }

    pub(crate) fn spawn_pager(&self, pager: &str) -> io::Result<PagerProcess> {
        let mut command = self.process_command(pager)?;
        command.stdin(Stdio::piped());
        let mut child = command.spawn()?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("pager process did not provide standard input"))?;
        Ok(PagerProcess {
            child,
            input: Some(input),
        })
    }

    pub(crate) fn run_editor(&self, editor: &str, path: &Path) -> io::Result<ExitStatus> {
        let mut command = self.process_command(editor)?;
        command.arg(path);
        command.status()
    }

    pub(crate) fn create_edit_temporary_file(
        &self,
        remote_path: &str,
    ) -> Result<EditTemporaryFile, EditTemporaryFileError> {
        EditTemporaryFile::create(&self.temporary_directory, remote_path)
    }

    fn process_command(&self, text: &str) -> io::Result<Command> {
        let invocation = command::parse(text).map_err(io::Error::other)?;
        let CommandInvocation::Command { name, arguments } = invocation else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "command is empty",
            ));
        };
        let mut command = Command::new(name);
        command.args(arguments);
        self.apply_process_environment(&mut command);
        Ok(command)
    }

    fn apply_process_environment(&self, command: &mut Command) {
        command
            .current_dir(&self.working_directory)
            .env_clear()
            .envs(
                self.process_environment
                    .iter()
                    .map(|(key, value)| (key, value)),
            );
    }
}

pub(crate) struct PagerProcess {
    child: Child,
    input: Option<ChildStdin>,
}

impl PagerProcess {
    pub(crate) fn write(&mut self, content: &[u8]) -> io::Result<()> {
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| io::Error::other("pager input is closed"))?;
        input.write_all(content)
    }

    pub(crate) fn finish(mut self) -> io::Result<ExitStatus> {
        drop(self.input.take());
        self.child.wait()
    }
}

pub(crate) enum EditFileCheck {
    Unchanged,
    Changed(File),
    ChangedButUnavailable(io::Error),
}

#[derive(Debug)]
pub(crate) struct EditTemporaryFile {
    path: PathBuf,
    file: Option<File>,
    original_digest: Option<Vec<u8>>,
}

impl EditTemporaryFile {
    fn create(directory: &Path, remote_path: &str) -> Result<Self, EditTemporaryFileError> {
        let extension = extension_from_remote_path(remote_path);
        let mut last_path = None;
        for _ in 0..TEMPORARY_FILE_ATTEMPTS {
            let suffix = temporary_suffix().map_err(|source| EditTemporaryFileError {
                path: last_path.clone(),
                source,
            })?;
            let filename = format!("cadaver-rs-edit-{suffix}{extension}");
            let path = directory.join(filename);
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            match options.open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                        original_digest: None,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    last_path = Some(path);
                }
                Err(source) => {
                    return Err(EditTemporaryFileError {
                        path: Some(path),
                        source,
                    });
                }
            }
        }
        Err(EditTemporaryFileError {
            path: last_path,
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "could not create a unique temporary file",
            ),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn file_mut(&mut self) -> io::Result<&mut File> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("temporary file is closed"))
    }

    pub(crate) fn close(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
            file.seek(SeekFrom::Start(0))?;
            self.original_digest = Some(file_digest(&mut file)?);
        }
        Ok(())
    }

    pub(crate) fn check_for_changes(&self) -> io::Result<EditFileCheck> {
        let metadata = fs::symlink_metadata(&self.path)?;
        if !metadata.file_type().is_file() {
            let error = match regular_file_metadata(&self.path) {
                Ok(_) => io::Error::other("temporary file changed while checking"),
                Err(error) => error,
            };
            return Ok(EditFileCheck::ChangedButUnavailable(error));
        }
        let original_digest = self
            .original_digest
            .as_deref()
            .ok_or_else(|| io::Error::other("temporary file has not been closed"))?;
        let mut file = open_edit_file(&self.path)?;
        if file_digest(&mut file)? == original_digest {
            return Ok(EditFileCheck::Unchanged);
        }
        file.seek(SeekFrom::Start(0))?;
        Ok(EditFileCheck::Changed(file))
    }

    pub(crate) fn remove(mut self) -> io::Result<()> {
        drop(self.file.take());
        fs::remove_file(&self.path)
    }
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
}

#[cfg(unix)]
impl FileIdentity {
    fn from_metadata(metadata: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }

    fn matches(self, metadata: &Metadata) -> bool {
        self == Self::from_metadata(metadata)
    }
}

#[cfg(windows)]
fn windows_file_identity(file: &File) -> io::Result<same_file::Handle> {
    same_file::Handle::from_file(file.try_clone()?)
}

#[cfg(any(unix, windows))]
pub(crate) fn open_edit_file(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let before_identity = {
        let before = regular_file_metadata(path)?;
        FileIdentity::from_metadata(&before)
    };
    #[cfg(windows)]
    let before_identity = {
        let _ = regular_file_metadata(path)?;
        same_file::Handle::from_path(path)?
    };
    let file = open_regular_edit_file(path)?;
    let after = file.metadata()?;
    #[cfg(unix)]
    let matches = before_identity.matches(&after);
    #[cfg(windows)]
    let matches = windows_file_identity(&file)? == before_identity;
    if !after.is_file() || !matches {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "temporary file changed while opening",
        ));
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn open_edit_file(_path: &Path) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "safe temporary-file opening is unavailable on this platform",
    ))
}

fn file_digest(file: &mut File) -> io::Result<Vec<u8>> {
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        let chunk = buffer
            .get(..length)
            .ok_or_else(|| io::Error::other("read exceeded the edit buffer"))?;
        hasher.update(chunk);
    }
    Ok(hasher.finalize().to_vec())
}

#[cfg(unix)]
fn open_regular_edit_file(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};

    let descriptor = open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    require_regular_edit_file(File::from(descriptor))
}

#[cfg(windows)]
fn open_regular_edit_file(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    require_regular_edit_file(file)
}

fn require_regular_edit_file(file: File) -> io::Result<File> {
    let metadata = file.metadata()?;
    if metadata.is_file() && !metadata.file_type().is_symlink() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "temporary file is not a regular file",
        ))
    }
}

fn regular_file_metadata(path: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_file() {
        return Ok(metadata);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if metadata.file_type().is_socket() {
            return Err(io::Error::other("No such device or address"));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "temporary file is not a regular file",
    ))
}

fn extension_from_remote_path(remote_path: &str) -> String {
    let component = remote_path.rsplit('/').next().unwrap_or_default();
    Path::new(component)
        .extension()
        .and_then(OsStr::to_str)
        .map_or_else(String::new, |extension| format!(".{extension}"))
}

fn temporary_suffix() -> io::Result<String> {
    let sequence = NEXT_TEMPORARY_FILE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| io::Error::other("temporary file sequence exhausted"))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut hasher = RandomState::new().build_hasher();
    std::process::id().hash(&mut hasher);
    sequence.hash(&mut hasher);
    timestamp.hash(&mut hasher);
    Ok(format!("{:06x}", hasher.finish() & 0x00ff_ffff))
}

fn default_pager() -> String {
    ["/usr/bin/less", "/bin/less"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .unwrap_or("/bin/more")
        .to_owned()
}

#[cfg(unix)]
pub(crate) fn status_code(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.into_raw()
}

#[cfg(not(unix))]
pub(crate) fn status_code(status: ExitStatus) -> i32 {
    status.code().map_or(1, |code| code)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test code")]

    #[cfg(unix)]
    use super::open_regular_edit_file;
    #[cfg(windows)]
    use super::windows_file_identity;
    use super::{EditFileCheck, EditTemporaryFile, LocalEnvironment, file_digest, open_edit_file};
    use std::{
        env,
        fs::{self, File, FileTimes, OpenOptions},
        io::{ErrorKind, Read, Seek, SeekFrom, Write},
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn file_digest_matches_the_sha256_known_vector() {
        let root = test_directory();
        let path = root.join("content");
        fs::write(&path, b"abc").expect("write digest input");
        let mut file = File::open(&path).expect("open digest input");

        let digest = file_digest(&mut file).expect("calculate file digest");

        assert_eq!(
            digest,
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad,
            ]
        );
        fs::remove_dir_all(root).expect("remove test directory");
    }

    fn test_directory() -> PathBuf {
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "cadaver-local-test-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create test directory");
        path
    }

    #[test]
    fn local_directory_changes_do_not_change_process_directory() {
        let root = test_directory();
        let start = root.join("start");
        let next_path = start.join("next");
        fs::create_dir_all(&next_path).expect("create nested directories");
        let next = fs::canonicalize(next_path).expect("resolve nested directory");
        let initial_process_directory = env::current_dir().expect("read process working directory");
        let mut local = LocalEnvironment::new(start.clone(), Vec::new());

        local
            .change_directory(Some("next"))
            .expect("change local working directory");

        assert_eq!(next.as_path(), local.working_directory());
        assert_eq!(
            initial_process_directory,
            env::current_dir().expect("read process working directory")
        );
        assert!(local.change_directory(Some("missing")).is_err());
        assert_eq!(next.as_path(), local.working_directory());
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(windows)]
    #[test]
    fn windows_file_identity_distinguishes_open_files() {
        let root = test_directory();
        let first_path = root.join("first");
        let second_path = root.join("second");
        fs::write(&first_path, b"first").expect("write first file");
        fs::write(&second_path, b"second").expect("write second file");
        let first = OpenOptions::new()
            .read(true)
            .open(&first_path)
            .expect("open first file");
        let second = OpenOptions::new()
            .read(true)
            .open(&second_path)
            .expect("open second file");

        assert_ne!(
            windows_file_identity(&first).expect("read first identity"),
            windows_file_identity(&second).expect("read second identity"),
        );
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(unix)]
    #[test]
    fn edited_temporary_file_accepts_atomic_replacement() {
        let root = test_directory();
        let mut temporary_file =
            EditTemporaryFile::create(&root, "/readme.txt").expect("create temporary file");
        let path = temporary_file.path().to_owned();
        temporary_file.close().expect("close temporary file");
        let replacement = root.join("replacement");
        fs::write(&replacement, b"edited contents").expect("write replacement file");
        fs::rename(replacement, &path).expect("replace temporary file");
        let mut file = match temporary_file
            .check_for_changes()
            .expect("check changed file")
        {
            EditFileCheck::Changed(file) => Some(file),
            EditFileCheck::Unchanged | EditFileCheck::ChangedButUnavailable(_) => None,
        }
        .expect("get changed file");
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .expect("read replacement file");

        assert_eq!(b"edited contents".as_slice(), contents.as_slice());
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn edit_temporary_file_uses_rust_identity() {
        let root = test_directory();
        let temporary_file =
            EditTemporaryFile::create(&root, "/readme.txt").expect("create temporary file");
        let filename = temporary_file
            .path()
            .file_name()
            .expect("temporary file has a filename")
            .to_string_lossy();

        assert!(filename.starts_with("cadaver-rs-edit-"));
        temporary_file.remove().expect("remove temporary file");
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(unix)]
    #[test]
    fn checked_editor_file_keeps_its_contents_for_upload() {
        let root = test_directory();
        let mut temporary_file =
            EditTemporaryFile::create(&root, "/readme.txt").expect("create temporary file");
        temporary_file
            .file_mut()
            .expect("get temporary file")
            .write_all(b"baseline")
            .expect("write baseline");
        temporary_file.close().expect("close temporary file");
        fs::write(temporary_file.path(), b"checked").expect("write editor contents");
        let mut file = match temporary_file
            .check_for_changes()
            .expect("check editor contents")
        {
            EditFileCheck::Changed(file) => Some(file),
            EditFileCheck::Unchanged | EditFileCheck::ChangedButUnavailable(_) => None,
        }
        .expect("get checked editor file");
        let replacement = root.join("replacement");
        fs::write(&replacement, b"replacement").expect("write replacement");
        fs::rename(&replacement, temporary_file.path()).expect("replace editor path");
        file.seek(SeekFrom::Start(0)).expect("rewind checked file");
        let mut uploaded_contents = Vec::new();
        file.read_to_end(&mut uploaded_contents)
            .expect("read checked file");

        assert_eq!(b"checked".as_slice(), uploaded_contents.as_slice());
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(unix)]
    #[test]
    fn editor_content_changes_are_detected_when_mtime_is_unchanged() {
        let root = test_directory();
        let mut temporary_file =
            EditTemporaryFile::create(&root, "/readme.txt").expect("create temporary file");
        temporary_file
            .file_mut()
            .expect("get temporary file")
            .write_all(b"before")
            .expect("write initial contents");
        temporary_file.close().expect("close temporary file");
        let path = temporary_file.path().to_owned();
        let original_modified = fs::metadata(&path)
            .expect("read original metadata")
            .modified()
            .expect("read original modification time");
        fs::write(&path, b"after!").expect("write changed contents");
        OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open changed file")
            .set_times(FileTimes::new().set_modified(original_modified))
            .expect("restore original modification time");

        assert!(matches!(
            temporary_file
                .check_for_changes()
                .expect("check changed file"),
            EditFileCheck::Changed(_)
        ));
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(unix)]
    #[test]
    fn regular_edit_file_open_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let root = test_directory();
        let target = root.join("target");
        let link = root.join("link");
        fs::write(&target, b"sentinel").expect("write sentinel");
        symlink(&target, &link).expect("create symbolic link");

        assert!(open_regular_edit_file(&link).is_err());
        assert_eq!(
            b"sentinel".as_slice(),
            fs::read(&target).expect("read sentinel")
        );
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn regular_edit_file_open_does_not_block_on_fifos() {
        use rustix::fs::{CWD, Mode, mkfifoat};
        use std::{io::Error, sync::mpsc, thread, time::Duration};

        let root = test_directory();
        let fifo = root.join("fifo");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).expect("create FIFO");
        let worker_path = fifo.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = thread::spawn(move || {
            sender
                .send(open_regular_edit_file(&worker_path).map(drop))
                .expect("send open result");
        });

        let first_result = receiver.recv_timeout(Duration::from_secs(1));
        let blocked = first_result.is_err();
        let open_result = match first_result {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let writer = OpenOptions::new()
                    .write(true)
                    .open(&fifo)
                    .expect("release blocking FIFO open");
                let result = receiver
                    .recv_timeout(Duration::from_secs(1))
                    .expect("receive FIFO open result");
                drop(writer);
                result
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(Error::other("open worker stopped without a result"))
            }
        };
        let worker_result = worker.join();
        fs::remove_dir_all(root).expect("remove test directory");

        assert!(!blocked, "FIFO open blocked waiting for a writer");
        assert!(worker_result.is_ok());
        assert!(open_result.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn edit_file_check_rejects_symlinks_and_sockets() {
        use std::os::unix::{fs::symlink, net::UnixListener};

        let root = test_directory();
        let regular_file = root.join("regular-file");
        let symlink_path = root.join("symlink");
        let socket_path = root.join("socket");
        fs::write(&regular_file, b"contents").expect("create regular file");
        symlink(&regular_file, &symlink_path).expect("create symbolic link");
        let _socket = UnixListener::bind(&socket_path).expect("create Unix socket");

        for path in [&symlink_path, &socket_path] {
            assert!(matches!(
                open_edit_file(path),
                Err(error) if error.kind() == ErrorKind::InvalidInput
                    || error.kind() == ErrorKind::Other
            ));
        }
        assert!(matches!(
            open_edit_file(&root.join("missing")),
            Err(error) if error.kind() == ErrorKind::NotFound
        ));
        fs::remove_dir_all(root).expect("remove test directory");
    }
}
