<script lang="ts">
  import { flow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';
</script>

<TopBar />
<main class="home">
  <h1>Welcome to Healing Hideaway</h1>
  <p class="muted">Take a breath. Booking takes about a minute.</p>

  <div class="tiles">
    <button class="tile primary" onclick={() => (flow.screen = 'service')}>
      <span class="display tile-title">Book a massage</span>
      <span>Pick a treatment, a time and you're set</span>
    </button>

    <button class="tile" onclick={() => (flow.screen = 'checkoutFind')}>
      <span class="display tile-title">Check out</span>
      <span class="muted">Look up today's visit and amount due</span>
    </button>
  </div>
</main>

<style>
  .home {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1.2rem;
    text-align: center;
  }
  h1 { font-size: 3rem; }
  .tiles {
    margin-top: 1.5rem;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 1.2rem;
    width: min(100%, 52rem);
  }
  :global(html[data-text-size='large']) .tiles { grid-template-columns: minmax(0, 1fr); }
  .tile {
    min-height: 10rem;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    padding: 1rem 1.4rem;
    border-radius: 1.4rem;
  }
  .tile-title { font-size: 2rem; }
  .tile.primary span:last-child { font-weight: 400; }
</style>
