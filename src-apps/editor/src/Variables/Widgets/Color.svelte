<script>
   let { value = $bindable(), ...props } = $props()

   function rgbaToHex({ r, g, b, a }) {
      const toHex = (v) =>
         Math.round(Math.min(1, Math.max(0, v)) * 255)
            .toString(16)
            .padStart(2, '0')

      return `#${toHex(r)}${toHex(g)}${toHex(b)}`
   }

   function hexToRgba(hex) {
      // Remove leading "#" if present
      hex = hex.replace(/^#/, '')

      // Expand shorthand form (#RGB) to full form (#RRGGBB)
      if (hex.length === 3) {
         hex = hex
            .split('')
            .map((c) => c + c)
            .join('')
      }

      if (hex.length !== 6) {
         throw new Error('Invalid hex color')
      }

      const bigint = parseInt(hex, 16)
      const r = ((bigint >> 16) & 255) / 255
      const g = ((bigint >> 8) & 255) / 255
      const b = (bigint & 255) / 255

      return { r, g, b, a: 1 }
   }
</script>

<input
   type="color"
   bind:value={() => rgbaToHex(value), (v) => (value = hexToRgba(v))}
   {...props}
/>
