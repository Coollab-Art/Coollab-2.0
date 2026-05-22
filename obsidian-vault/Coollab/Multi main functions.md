- For TilingPattern2D
- For PointSet?
  
Alpha, UV, Depth, Material, etc. are all separate info from the "main" type (e.g. Color). They should be available as a separate function, especially Alpha: this allows implementing "FloatWithAlpha" transparently. Also allows "Poincarre Disk" node to be a UV->UV which also sets Alpha = 0 in some regions, because UV should be undefined in these regions. (Or maybe better, Poincarre should be a `UV->Optional<UV>` node, and in case it returns None then we know to not render anything there ([[Optional in shaders]])
(BUT how do we handle premultiplied alpha? -> Actually it's not a big deal, if a node requires sRGB_PremultipliedA, then we just eval the color and alpha and generate the requested vec4 with color and alpha)
This will allow to eval the alpha map first, and then only if it's not zero we do evaluate the color map (NB: technically for straight alpha you could have some color info even if alpha is zero, but who cares? And for premultiplied alpha you could have non-zero color with zero alpha, to express an additive image, but again who cares?) This will be a nice optimization when doing a lot of masking and compositing of layers (and I don't think it pessimizes much in the case where alpha is non-zero everywhere)
"Mask Image" node can be implemented as UV->Alpha, it doesn't need to care about the color part at all! Which also automatically makes it work with any [[Color Spaces]], and also with greyscale!
We had this issue in Coollab1, does this new idea fix it?
> ## Alpha forwarding is not applied when taking an INPUT UV->Color
> The image modifiers that are nodes of type UV->Color taking a UV->Color as input have to deal with alpha manually, otherwise it will just be discarded.

To indicate which functions are main functions, put a field in the JSON (maybe if it's omitted we default to a single function called 'main' (for simplicity, and compatibility with ISF, but it hides the fact that this field exists))