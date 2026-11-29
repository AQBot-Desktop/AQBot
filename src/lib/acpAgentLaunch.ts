export interface AcpAgentLaunchInput {
  command: string;
  args: string[];
}

function splitArgs(text: string): string[] {
  return text
    .split(/\s+/)
    .map((part) => part.trim())
    .filter(Boolean);
}

/**
 * Normalize the custom Agent form into a launch command and argument list.
 *
 * A whole command line typed into the command field (`opencode acp`) would be
 * spawned as a single program name and never start, so a bare command that
 * contains whitespace is split and its trailing words become leading args.
 * Paths (anything with a separator, e.g. `C:\Program Files\nodejs\npx.cmd`)
 * are kept intact because spaces are legitimate there.
 */
export function normalizeAcpAgentLaunch(command: string, argsText: string): AcpAgentLaunchInput {
  const trimmed = command.trim();
  const args = splitArgs(argsText);
  if (!/\s/.test(trimmed) || /[\\/]/.test(trimmed)) {
    return { command: trimmed, args };
  }
  const [program, ...inline] = splitArgs(trimmed);
  return { command: program, args: [...inline, ...args] };
}
