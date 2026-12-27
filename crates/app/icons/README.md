# Phosphor Icons

These SVGs use the bold and fill weights from `@phosphor-icons/webcomponents`
2.1.5 under the [MIT license](../../../apple/scripts/licenses/Phosphor-2.1.5.txt).
Files ending in `-fill.svg` use the fill weight. All others use bold.
The `viewBox="16 16 224 224"` crops 16 units of padding from each edge.

If a path extends outside 16–240 on either axis, scale it uniformly about
(128, 128) until its farthest edge meets the viewBox. Use the actual curve
extrema when computing the bounds. The following 32 icons need scaling.

- `arrow-clockwise`, `arrow-counter-clockwise`, `broadcast`, `clipboard-text`, `cloud`, `code`, `cpu`
- `cube`, `export`, `eye`, `eye-slash`, `funnel-simple`, `gauge`, `key`
- `lightning`, `link`, `lock`, `network`, `package`, `play`, `push-pin`
- `push-pin-slash`, `puzzle-piece`, `seal-check`, `shield`, `shield-check`, `sparkle`, `stack`, `star`, `trash`
- `warning`, `warning-fill`

`path.svg` is the regular weight drawn again with the stroke width of the bold weight.

Three variants change orientation independently of scaling.

- `sidebar-mirror.svg` mirrors `sidebar.svg` horizontally.
- `square-half-mirror.svg` mirrors `square-half.svg` horizontally.
- `square-half-bottom-flip.svg` flips `square-half-bottom.svg` vertically.
