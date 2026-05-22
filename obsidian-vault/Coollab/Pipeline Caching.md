[[Compiler]] [[Runtime]]

- TODO Use uuids for a mapping between descriptors and the actual objects, this way the compiler can assign the same uuid to a pipeline desc
  if it hasn't changed between the old and new render graph, and so the runtime will know it doesn't need to regenerate the pipeline
- TODO several instances of the same scene should share the render pipelines (though that might be a pretty small optimization)
