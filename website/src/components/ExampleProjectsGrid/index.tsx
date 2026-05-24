import React from "react";
import ExampleProjectCard from "@site/src/components/ExampleProjectCard/ExampleProjectCard";
const { authors, projects, thumbnail } = require("@site/src/data/example-projects");

export default function ExampleProjectsGrid() {
  return (
    <div
      style={{
        display: "grid",
        gridTemplateColumns: "repeat(auto-fill, minmax(280px, 1fr))",
        gap: "1.5rem",
        marginTop: "2rem",
      }}
    >
      {projects.map((project) => {
        const author = authors[project.authorId];
        return (
          <ExampleProjectCard
            key={project.slug}
            title={project.title}
            slug={`/Examples/${project.slug}`}
            author={author ? author.name : "Unknown"}
            authorLink={author?.link}
            image={thumbnail(project)}
          />
        );
      })}
    </div>
  );
}
