import { AGENT_ICONS } from './agentIcons'

/**
 * The mark and colour a request wears: the agent that asks ("Claude Code"
 * shows the Claude mark), or the Nod mark for scripts and agents we have no
 * icon for. Mirrors android/.../notifications/AgentBrand.kt; the paths come
 * from android/scripts/generate_agent_icons.py.
 */
export interface AgentBrand {
  icon: keyof typeof AGENT_ICONS
  /** Brand colour, or null for black marks (drawn in the theme's foreground). */
  color: string | null
  names: string[]
}

const BRANDS: AgentBrand[] = [
  { icon: 'claude', color: '#D97757', names: ['claude'] },
  { icon: 'cursor', color: null, names: ['cursor'] },
  { icon: 'gemini', color: '#8E75B2', names: ['gemini'] },
  { icon: 'windsurf', color: null, names: ['windsurf', 'codeium'] },
  // VS Code's MCP client is Copilot; the CLI names it after the first word ("Visual").
  {
    icon: 'copilot',
    color: null,
    names: ['copilot', 'vscode', 'visual studio code', 'visual'],
  },
  { icon: 'cline', color: null, names: ['cline'] },
  { icon: 'zed', color: '#084CCF', names: ['zed'] },
  { icon: 'opencode', color: null, names: ['opencode'] },
  { icon: 'warp', color: '#01A4FF', names: ['warp'] },
  { icon: 'mistral', color: '#FA520F', names: ['mistral'] },
]

/** Matches whole words, so "Claude Code", "claude-ai" and "Gemini CLI" find their brand; null = Nod. */
export const agentBrand = (agent: string): AgentBrand | null => {
  const words = agent
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean)
  const phrase = words.join(' ')
  return (
    BRANDS.find((brand) =>
      brand.names.some((name) =>
        name.includes(' ') ? phrase.includes(name) : words.includes(name),
      ),
    ) ?? null
  )
}
