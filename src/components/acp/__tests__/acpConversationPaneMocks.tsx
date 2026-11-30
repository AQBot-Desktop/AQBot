// Shared vi.mock factories for AcpConversationPane test files.
// Keep this module self-contained (no imports of Acp* modules or stores) to
// avoid circular init hangs when factories load it via dynamic import.

export function createChatMarkdownSharedMock() {
  function decodeXml(value: string) {
    return value
      .replace(/&lt;/g, '<')
      .replace(/&gt;/g, '>')
      .replace(/&quot;/g, '"')
      .replace(/&apos;/g, "'")
      .replace(/&amp;/g, '&');
  }
  function MockChatMarkdown({ content }: { content?: string }) {
    const text = content ?? '';
    const planMatch = text.match(/<acp-plan\b([^>]*)>([\s\S]*?)<\/acp-plan>/i);
    if (!planMatch) {
      return <div data-testid="chat-markdown" data-content={text} />;
    }
    const attrsRaw = planMatch[1] ?? '';
    const planId = attrsRaw.match(/\bid="([^"]*)"/i)?.[1] ?? '';
    const status = attrsRaw.match(/\bstatus="([^"]*)"/i)?.[1] ?? 'approved';
    const title = attrsRaw.match(/\btitle="([^"]*)"/i)?.[1] ?? 'Plan review';
    const body = decodeXml(planMatch[2] ?? '').trim() || title;
    // Pending markers are composer-only (match AcpPlanNode).
    if (status === 'pending') {
      const [before, after = ''] = text.split(planMatch[0]);
      return (
        <div data-testid="chat-markdown" data-content={text}>
          {before.trim() ? <span data-testid="markdown-before">{before.trim()}</span> : null}
          {after.trim() ? <span data-testid="markdown-after">{after.trim()}</span> : null}
        </div>
      );
    }
    const [before, after = ''] = text.split(planMatch[0]);
    return (
      <div data-testid="chat-markdown" data-content={text}>
        {before.trim() ? <span data-testid="markdown-before">{before.trim()}</span> : null}
        <div
          className="acp-plan-node"
          data-type="acp-plan"
          data-plan-id={planId}
          data-testid="inline-acp-plan"
          style={{ width: '100%', maxWidth: '100%' }}
        >
          <div data-testid="chat-markdown" data-content={body}>{body}</div>
          <span>{title}</span>
          <span>{status === 'abandoned' ? '已取消' : status === 'approved' ? '已批准执行' : status}</span>
        </div>
        {after.trim() ? <span data-testid="markdown-after">{after.trim()}</span> : null}
      </div>
    );
  }

  return {
    ChatMarkdownRenderer: MockChatMarkdown,
    ThinkNode: () => null,
    getCustomAttr: (
      attrs: Record<string, string> | Array<[string, string]> | null | undefined,
      name: string,
    ) => {
      if (!attrs) return undefined;
      if (Array.isArray(attrs)) {
        for (const entry of attrs) {
          if (Array.isArray(entry) && entry[0] === name) return entry[1];
        }
        return undefined;
      }
      const value = attrs[name];
      return typeof value === 'string' ? value : undefined;
    },
    getChatCodeThemes: () => ({ darkTheme: 'dark', lightTheme: 'light', themes: [] }),
  };
}

export function createAcpAgentIconMock() {
  return { AcpAgentIcon: () => <span data-testid="acp-agent-icon" /> };
}

export function createProviderIconsMock() {
  return {
    hasKnownModelIcon: (modelId: string) => /gpt|claude|gemini|grok/i.test(modelId),
    SmartModelIcon: ({ modelId }: { modelId: string }) => (
      <span data-testid="smart-model-icon">{modelId}</span>
    ),
  };
}
