// Fetch and verify the agent skills pinned in .agents/skills.json.
//   node tools/skills.ts fetch   download every skill at its pinned commit
//   node tools/skills.ts check   offline: committed skills match their hashes
//   node tools/skills.ts pin     record the hashes of what fetch downloaded
// Fetching needs git and network; check needs neither, so CI can run it.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { Schema } from "effect";

const Skill = Schema.Struct({
  name: Schema.String,
  repo: Schema.String,
  commit: Schema.String,
  path: Schema.String,
  license: Schema.String,
  vendored: Schema.Boolean,
  sha256: Schema.String,
});
const Manifest = Schema.Struct({ $comment: Schema.String, skills: Schema.Array(Skill) });

const root = fileURLToPath(new URL("../.agents/", import.meta.url));
const manifestPath = join(root, "skills.json");
const skillsDir = join(root, "skills");
const manifest = Schema.decodeSync(Schema.fromJsonString(Manifest))(
  readFileSync(manifestPath, "utf8"),
);

const filesUnder = (dir: string): ReadonlyArray<string> =>
  readdirSync(dir)
    .flatMap((entry) => {
      const full = join(dir, entry);
      return statSync(full).isDirectory() ? filesUnder(full) : [full];
    })
    .toSorted();

/** One hash over every file's path and bytes, so renames and edits both change it. */
const hashDir = (dir: string): string => {
  const hash = createHash("sha256");
  for (const file of filesUnder(dir)) {
    hash.update(relative(dir, file).replaceAll("\\", "/"));
    hash.update("\0");
    hash.update(readFileSync(file));
    hash.update("\0");
  }
  return hash.digest("hex");
};

const git = (cwd: string, ...args: ReadonlyArray<string>) =>
  execFileSync("git", args, { cwd, stdio: ["ignore", "pipe", "inherit"] });

const fetchSkills = () => {
  const byCheckout = Map.groupBy(manifest.skills, (skill) => `${skill.repo}@${skill.commit}`);
  for (const [, group] of byCheckout) {
    const first = group[0];
    if (first === undefined) continue;
    const work = mkdtempSync(join(tmpdir(), "skills-"));
    try {
      git(work, "init", "-q");
      git(work, "fetch", "-q", "--depth", "1", `https://github.com/${first.repo}`, first.commit);
      git(work, "checkout", "-q", "FETCH_HEAD");
      for (const skill of group) {
        const target = join(skillsDir, skill.name);
        rmSync(target, { recursive: true, force: true });
        cpSync(join(work, skill.path), target, { recursive: true });
        console.log(`fetched ${skill.name}  ${skill.repo}@${skill.commit.slice(0, 12)}`);
      }
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  }
};

const pin = () => {
  const skills = manifest.skills.map((skill) => ({
    ...skill,
    sha256: hashDir(join(skillsDir, skill.name)),
  }));
  writeFileSync(manifestPath, `${JSON.stringify({ ...manifest, skills }, null, 2)}\n`);
};

const check = (): number => {
  let failures = 0;
  const names = new Set<string>();
  for (const skill of manifest.skills) {
    const problems = [
      names.has(skill.name) ? "duplicate name" : "",
      /^[0-9a-f]{40}$/.test(skill.commit) ? "" : "commit is not a full SHA",
      /^[0-9a-f]{64}$/.test(skill.sha256) ? "" : "no recorded sha256 (run pin)",
      skill.vendored && skill.license !== "MIT" ? "only MIT skills may be committed" : "",
    ].filter((problem) => problem !== "");
    names.add(skill.name);
    const dir = join(skillsDir, skill.name);
    if (skill.vendored && problems.length === 0) {
      if (!existsSync(join(dir, "SKILL.md"))) problems.push("missing; run `pnpm skills:fetch`");
      else if (hashDir(dir) !== skill.sha256)
        problems.push("differs from the pinned upstream copy");
    }
    for (const problem of problems) console.error(`${skill.name}: ${problem}`);
    failures += problems.length;
  }
  console.log(`${manifest.skills.length} skills pinned, ${failures} problems`);
  return failures === 0 ? 0 : 1;
};

const command = process.argv[2];
if (command === "fetch") fetchSkills();
else if (command === "pin") pin();
else if (command === "check") process.exitCode = check();
else {
  console.error("usage: node tools/skills.ts fetch | check | pin");
  process.exitCode = 2;
}
