<script>
  let { name, imageSrc } = $props()
</script>

<div class="node">
  <img src={imageSrc} />
  {name}
</div>

<style>
  .node {
    background-color: red;
    display: flex;
    flex-direction: column;
    cursor: pointer;
    width: fit-content;
    padding: 5px;
  }

  .node img {
    width: 75px;
    height: 75px;
    object-fit: cover;
  }
</style>
