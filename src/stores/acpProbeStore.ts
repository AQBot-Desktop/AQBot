import { create } from 'zustand';
import { invoke } from '@/lib/invoke';
import type { AgentProbeResult } from '@/types/acp';

/**
 * Availability of configured ACP Agent commands, as resolved by the backend
 * with the same lookup the process launch uses. Kept out of `acpStore` so the
 * settings page can refresh it without touching runtime session state.
 */
interface AcpProbeState {
  results: Record<string, AgentProbeResult>;
  probing: Record<string, boolean>;
  probeAgent: (agentId: string) => Promise<AgentProbeResult | null>;
  probeAll: () => Promise<void>;
  forget: (agentId: string) => void;
}

let probeAllGeneration = 0;

export const useAcpProbeStore = create<AcpProbeState>((set) => ({
  results: {},
  probing: {},

  probeAgent: async (agentId) => {
    set((s) => ({ probing: { ...s.probing, [agentId]: true } }));
    try {
      const result = await invoke<AgentProbeResult>('acp_probe_agent', { agentId });
      set((s) => ({ results: { ...s.results, [agentId]: result } }));
      return result;
    } catch {
      return null;
    } finally {
      set((s) => ({ probing: { ...s.probing, [agentId]: false } }));
    }
  },

  probeAll: async () => {
    const generation = ++probeAllGeneration;
    try {
      const list = await invoke<AgentProbeResult[]>('acp_probe_all');
      if (generation !== probeAllGeneration) return;
      set({
        results: Object.fromEntries(list.map((result) => [result.agentId, result])),
      });
    } catch {
      // Probing is advisory; a failed probe must not block the settings page.
    }
  },

  forget: (agentId) => {
    set((s) => {
      const { [agentId]: _removed, ...results } = s.results;
      return { results };
    });
  },
}));
