//! One Docker-owned, short-lived reader across the desktop reader and server.
//! A unique name arbitrates concurrent starts. The name is never authority:
//! verify the full ID and immutable mount and sandbox settings before exec.
use super::*;

const OWNER: &str = "herdr.history.reader=v1";
const WATCH: &str = r#"import signal,socket
signal.alarm(90)
s=socket.socket(socket.AF_UNIX,socket.SOCK_DGRAM)
s.bind('\0herdr.history')
s.settimeout(10)
while True:
    try: s.recv(1)
    except TimeoutError: break
"#;
// Abstract sockets are local to this network namespace. No writable mounts,
// host listener, signals to other processes or permanent supervisor.
pub(super) const PULSE: &str = r#"import socket; socket.socket(socket.AF_UNIX,socket.SOCK_DGRAM).sendto(b'.','\0herdr.history'); "#;

impl<E: Exec> Local<'_, E> {
    fn lease_id(&self, name: &str) -> Result<Option<String>, Error> {
        let filter = format!("name=^/{name}$");
        let id = line(self.cmd(
            &[
                "ps",
                "--quiet",
                "--no-trunc",
                "--filter",
                &filter,
                "--filter",
                "label=herdr.history.reader=v1",
            ],
            &[],
        )?)?;
        if id.is_empty() {
            return Ok(None);
        }
        if !digest(&id) {
            return Err(Invalid);
        }
        let fmt = r#"[{{json .Id}},{{json .Image}},{{json .Name}},{{.State.Running}},{{json .Config.User}},{{json .Config.Entrypoint}},{{json .Config.Cmd}},{{json .HostConfig.NetworkMode}},{{.HostConfig.ReadonlyRootfs}},{{.HostConfig.AutoRemove}},{{.HostConfig.Privileged}},{{json .HostConfig.CapDrop}},{{json .HostConfig.SecurityOpt}},{{len .Mounts}},{{json .HostConfig.Mounts}}]"#;
        let v: Value = serde_json::from_slice(
            &self.cmd(&["container", "inspect", "--format", fmt, &id], &[])?,
        )
        .map_err(|_| Invalid)?;
        let mount = &v[14][0];
        if v[0] != id
            || v[1] != self.image
            || v[2] != format!("/{name}")
            || v[3] != true
            || v[4] != "1000"
            || v[5] != json!(["/usr/bin/python3"])
            || v[6] != json!(["-IB", "-c", WATCH])
            || v[7] != "none"
            || v[8] != true
            || v[9] != true
            || v[10] != false
            || v[11] != json!(["ALL"])
            || v[12] != json!(["no-new-privileges"])
            || v[13] != 1
            || v[14].as_array().map(Vec::len) != Some(1)
            || mount["Source"] != self.volume()?
            || mount["Type"] != "volume"
            || mount["Target"] != "/projects"
            || mount["ReadOnly"] != true
            || mount["VolumeOptions"]["NoCopy"] != true
            || mount["VolumeOptions"]["Subpath"] != "projects"
        {
            return Err("cc101_mount_unverified");
        }
        Ok(Some(id))
    }

    pub(in crate::history::providers::cc101) fn lease(&self) -> Result<String, Error> {
        let name = format!(
            "herdr-history-v1-{}-{}",
            self.source,
            self.image.strip_prefix("sha256:").ok_or(Invalid)?
        );
        if let Some(id) = self.lease_id(&name)? {
            return Ok(id);
        }
        self.require_subpath()?;
        let mut args = vec!["run", "--rm", "-d", "--name", &name, "--label", OWNER];
        let mount = self.project_mount()?;
        args.extend(self.isolation(&mount));
        args.extend([&self.image as &str, "-IB", "-c", WATCH]);
        // Another instance may have won the race. Never kill or exec by name.
        // Even if the client disconnects, the in-container deadline and --rm apply.
        let started = self.cmd(&args, &[]).and_then(line);
        let id = self
            .lease_id(&name)?
            .ok_or_else(|| started.as_ref().err().copied().unwrap_or(Invalid))?;
        if started.is_ok_and(|created| created != id) {
            return Err(Invalid);
        }
        Ok(id)
    }

    pub(in crate::history::providers::cc101) fn inventory(
        &self,
        mut q: Value,
    ) -> Result<Vec<u8>, Error> {
        let id = self.lease()?;
        q["mode"] = json!("helper");
        q["lease"] = json!(true);
        self.read(vec!["exec", "-i", &id, "/usr/bin/python3"], q)
    }
}
