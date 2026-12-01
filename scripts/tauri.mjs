import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");

const cargoBin = path.join(os.homedir(), ".cargo", "bin");
const vsCmakeCandidates = [
  "C:\\Program Files (x86)\\Microsoft Visual Studio\\2019\\BuildTools\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin",
  "C:\\Program Files\\Microsoft Visual Studio\\2022\\BuildTools\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin",
  "C:\\Program Files\\Microsoft Visual Studio\\2022\\Community\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin",
];

const pathKey =
  Object.keys(process.env).find((k) => k.toLowerCase() === "path") ?? "PATH";
let currentPath = process.env[pathKey] ?? "";

for (const extraDir of [cargoBin, ...vsCmakeCandidates]) {
  if (
    fs.existsSync(extraDir) &&
    !currentPath.toLowerCase().includes(extraDir.toLowerCase())
  ) {
    currentPath = `${extraDir}${path.delimiter}${currentPath}`;
  }
}
process.env[pathKey] = currentPath;

const localLlvm = path.join(rootDir, "src-tauri", ".tools", "llvm");
if (fs.existsSync(localLlvm)) {
  process.env.LIBCLANG_PATH = localLlvm;
}
delete process.env.WHISPER_DONT_GENERATE_BINDINGS;

const tauriJs = path.join(
  rootDir,
  "node_modules",
  "@tauri-apps",
  "cli",
  "tauri.js"
);

const child = spawn(process.execPath, [tauriJs, ...process.argv.slice(2)], {
  stdio: "inherit",
  cwd: rootDir,
  env: process.env,
});

child.on("exit", (code) => {
  process.exit(code ?? 0);
});
