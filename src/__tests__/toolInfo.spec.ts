import { describe, expect, it } from "vitest";
import { extractShellCommandText, summarizeToolInfo } from "../features/chat/utils/tool-info";

describe("summarizeToolInfo shell commands", () => {
  it("strips PowerShell OutputEncoding prefix and preserves actual command and args", () => {
    const rawInput = JSON.stringify({
      cmd: "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; git status --short",
    });

    expect(summarizeToolInfo("exec_command", rawInput)).toBe("git status --short");
  });

  it("strips multi-line PowerShell UTF-8 preamble lines before the real command", () => {
    const rawInput = JSON.stringify({
      cmd: [
        "[Console]::InputEncoding = [System.Text.Encoding]::UTF8",
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8",
        "$OutputEncoding = [System.Text.Encoding]::UTF8",
        'rg -n "foo" src/',
      ].join("\n"),
    });

    expect(summarizeToolInfo("exec_command", rawInput)).toBe('rg -n "foo" src/');
  });

  it("strips chcp and chained directory change when followed by a command", () => {
    const rawInput = JSON.stringify({
      command: "chcp 65001 >nul && cd D:\\repo && cargo test -p nova-core",
    });

    expect(summarizeToolInfo("bash", rawInput)).toBe("cargo test -p nova-core");
  });

  it("keeps standalone cd command when no subsequent command exists", () => {
    const rawInput = JSON.stringify({
      cmd: "cd /path/to/dir",
    });

    expect(summarizeToolInfo("exec_command", rawInput)).toBe("cd /path/to/dir");
  });

  it("extracts and summarizes streaming partial JSON command input", () => {
    const rawInput = '{"cmd":"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; npm test';

    expect(summarizeToolInfo("exec_command", rawInput)).toBe("npm test");
  });

  it("preserves full un-truncated command via extractShellCommandText for tooltip inspection", () => {
    const fullCmd =
      "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; cargo test -p nova-core -- --nocapture";
    const rawInput = JSON.stringify({ cmd: fullCmd });

    expect(extractShellCommandText(rawInput)).toBe(fullCmd);
  });
});
