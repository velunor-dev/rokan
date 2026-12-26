// The plugin of e2e_plugins.rs. A function whose name /srv/hang holds hangs in two child processes, one of them in the
// background, until it is killed.
const CONF = "/etc/rokan-fixture.conf";
const LIMIT = 2 << 20;

function begin(name) {
  rokan.log(`began ${name}`);
  if ((rokan.read("/srv/hang") ?? "").trim() === name) {
    rokan.exec("sh", ["-c", "sleep 30117 & sleep 30118"]);
  }
}

function fill(row) {
  const rows = [];
  for (let size = 2; ; ) {
    const next = row(rows.length);
    size += JSON.stringify(next).length + 1;
    if (size > LIMIT) return rows;
    rows.push(next);
  }
}

export function prepare() {
  begin("prepare");
}

export function install(ctx) {
  begin("install");
  rokan.write(CONF, `version=${ctx.version}\n`, { mode: "0644" });
}

export function update(ctx) {
  begin("update");
  rokan.write(CONF, `version=${ctx.version} old=${ctx.old_version}\n`);
}

export function uninstall() {
  begin("uninstall");
  rokan.exec("rm", ["-f", CONF]);
}

export const queries = {
  status(ctx) {
    const unit = "rokan-fixture.service";
    return [{ name: unit, state: rokan.exec("systemctl", ["is-active", unit]).stdout.trim(), version: ctx.version }];
  },
  wide: () => fill((i) => ({ name: `r${i}`, a: "a".repeat(1024), b: "b".repeat(1024) })),
  tiny: () => fill((i) => ({ n: `r${i}` })),
};

export const actions = {
  note(ctx, args) {
    rokan.write("note", args.password, { mode: "0600" });
  },
  work(ctx, args) {
    begin("work");
    rokan.write("work", args.password, { mode: "0600" });
  },
};
