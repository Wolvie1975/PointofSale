<!-- CO2-Visit: shows only first name, treatment, length, time, and amount due. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { formatPrice } from '$lib/api';
  import { flow, resetFlow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';

  const v = flow.checkoutVisit;

  onMount(() => {
    const t = setTimeout(resetFlow, 30_000);
    return () => clearTimeout(t);
  });
</script>

<TopBar label="Check out" />
<main class="visit">
  {#if v}
    <h1>Hi {v.firstName}</h1>
    <dl>
      <dt>Treatment</dt><dd>{v.serviceName}, {v.minutes} min</dd>
      <dt>Time</dt><dd>{v.startLabel}</dd>
      <dt>Amount due</dt><dd>{formatPrice(v.priceCents)}</dd>
    </dl>
  {/if}
  <p class="muted">Please pay with Lindsey on her mobile device.</p>
  <button class="primary" onclick={resetFlow}>Done</button>
</main>

<style>
  .visit { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 1.2rem; text-align: center; }
  h1 { font-size: 2.8rem; }
  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 0.6rem 1.5rem;
    margin: 0.5rem 0;
    padding: 1.2rem 1.6rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 1.2rem;
    text-align: left;
  }
  dt { color: var(--muted); }
  dd { margin: 0; font-weight: 700; }
  button { margin-top: 0.5rem; min-width: 12rem; }
</style>
