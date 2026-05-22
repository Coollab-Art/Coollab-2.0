[[Runtime]]

- TODO a NeverChanges node should better be a simple constant like a Variable than an actual node no? What are examples of NeverChanges nodes? Except for the RtnTransparent which I think we should remove, in favor of a special TextureSource::Transparent (and TextureSource::Dummy). Since in many places we might want a transparent texture, and if we all link to different RtnTransparent nodes we always have to pay the cost of creating a texture (small cost, but still)
