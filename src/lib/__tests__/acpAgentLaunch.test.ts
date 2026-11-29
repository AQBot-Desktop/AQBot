import { describe, expect, it } from 'vitest';
import { normalizeAcpAgentLaunch } from '../acpAgentLaunch';

describe('normalizeAcpAgentLaunch', () => {
  it('keeps a plain command and splits args on whitespace', () => {
    expect(normalizeAcpAgentLaunch(' pi-acp ', '  --verbose   --x ')).toEqual({
      command: 'pi-acp',
      args: ['--verbose', '--x'],
    });
  });

  it('moves words typed into the command field in front of the args', () => {
    expect(normalizeAcpAgentLaunch('opencode acp', '')).toEqual({
      command: 'opencode',
      args: ['acp'],
    });
    expect(normalizeAcpAgentLaunch('npx -y pi-acp', '--debug')).toEqual({
      command: 'npx',
      args: ['-y', 'pi-acp', '--debug'],
    });
  });

  it('keeps paths that contain spaces intact', () => {
    expect(normalizeAcpAgentLaunch('C:\\Program Files\\nodejs\\npx.cmd', '-y pi-acp')).toEqual({
      command: 'C:\\Program Files\\nodejs\\npx.cmd',
      args: ['-y', 'pi-acp'],
    });
    expect(normalizeAcpAgentLaunch('/Applications/My Agent/bin/agent', 'acp')).toEqual({
      command: '/Applications/My Agent/bin/agent',
      args: ['acp'],
    });
  });
});
