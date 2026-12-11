#!/usr/bin/env node
// Runs the build for this machine. The package holds one per platform, in
// bin/<platform>-<arch>, from the release archives.
import {spawnSync} from "node:child_process";
import {existsSync} from "node:fs";
import {fileURLToPath} from "node:url";

const build = `${process.platform}-${process.arch}`;
const binary = fileURLToPath(new URL(`bin/${build}/agses`, import.meta.url));
if (!existsSync(binary)) {
  console.error(`agses: this package has no build for ${build}`);
  process.exit(1);
}

const result = spawnSync(binary, process.argv.slice(2), {stdio: "inherit"});
if (result.error) throw result.error;
if (result.signal) process.kill(process.pid, result.signal);
process.exit(result.status ?? 1);
