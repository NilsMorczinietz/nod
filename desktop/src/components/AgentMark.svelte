<!--
  The asking agent's mark, like the phone's notification avatar: the agent's
  silhouette in white on its brand colour (black marks invert with the theme).
  Agents without an icon get the Nod mark.
-->
<script lang="ts">
  import { agentBrand } from '../lib/agentBrand'
  import { AGENT_ICONS } from '../lib/agentIcons'
  import Mark from './Mark.svelte'

  let { agent, size = 24 }: { agent: string; size?: number } = $props()

  const brand = $derived(agentBrand(agent))
</script>

{#if brand}
  <span
    class="avatar"
    class:mono={!brand.color}
    style:width="{size}px"
    style:height="{size}px"
    style:--brand={brand.color}
    title={agent}
  >
    <svg
      viewBox="0 0 24 24"
      width={Math.round(size * 0.58)}
      height={Math.round(size * 0.58)}
      aria-hidden="true"
    >
      <path d={AGENT_ICONS[brand.icon]} />
    </svg>
  </span>
{:else}
  <Mark {size} />
{/if}

<style>
  .avatar {
    flex: none;
    display: grid;
    place-items: center;
    border-radius: var(--radius-full);
    background: var(--brand);
    fill: #ffffff;
  }
  .avatar.mono {
    background: var(--c-foreground);
    fill: var(--c-card);
  }
  svg {
    display: block;
  }
</style>
