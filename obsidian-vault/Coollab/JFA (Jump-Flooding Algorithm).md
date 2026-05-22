https://youtu.be/nKJgUsAU2d0
https://discord.com/channels/823853172619083816/1350894496874758175 (shadertoy implementation, and many other resources)
Ben Golus has some cool tricks to do antialisaing on it : https://bgolus.medium.com/the-quest-for-very-wide-outlines-ba82ed442cd9

Then we could do a glow for image, that takes the glow color from the nearest pixel in the image, since JFA gives not only the distance but actually the nearest pixel
Or just something that samples the image at the closest point from the mask; making some "clamp" effect but on the mask instead of the rectangle

## TODO
- When sampling outside the texture, use linear approximation to extrapolate the distance field (like i did for fonts at Spiders)
- Try Ben Golus anti-aliasing again