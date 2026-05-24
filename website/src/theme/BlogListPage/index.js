import React from "react";
import clsx from "clsx";
import useBaseUrl from "@docusaurus/useBaseUrl";
import BlogLayout from "@theme/BlogLayout";
import BlogListPaginator from "@theme/BlogListPaginator";
import SearchMetadata from "@theme/SearchMetadata";
import {
  PageMetadata,
  HtmlClassNameProvider,
  ThemeClassNames,
} from "@docusaurus/theme-common";
import BlogCard from "./BlogCard";
import styles from "./styles.module.css";

export default function BlogListPage(props) {
  const { metadata, items, sidebar } = props;
  const title = metadata.blogTitle || "Blog";
  const description = metadata.blogDescription;
  const image = useBaseUrl("/img/page-blog.webp");

  return (
    <HtmlClassNameProvider
      className={clsx(
        ThemeClassNames.wrapper.blogPages,
        ThemeClassNames.page.blogListPage,
      )}
    >
      <PageMetadata title={title} description={description} image={image} />
      <SearchMetadata tag="blog_posts_list" />
      <BlogLayout sidebar={sidebar}>
        <header className={styles.header}>
          <h1 className={styles.headerTitle}>{title}</h1>
        </header>
        <div className={styles.grid}>
          {items.map((item) => (
            <BlogCard key={item.content.metadata.permalink} post={item} />
          ))}
        </div>
        <BlogListPaginator metadata={metadata} />
      </BlogLayout>
    </HtmlClassNameProvider>
  );
}
