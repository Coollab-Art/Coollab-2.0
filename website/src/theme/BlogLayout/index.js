import React from "react";
import clsx from "clsx";
import Layout from "@theme/Layout";
import BlogSidebar from "@theme/BlogSidebar";
import styles from "./styles.module.css";

export default function BlogLayout(props) {
  const { sidebar, toc, children, ...layoutProps } = props;
  const hasSidebar = sidebar && sidebar.items.length > 0;
  const hasTOC = Boolean(toc);

  return (
    <Layout
      {...layoutProps}
      wrapperClassName={styles.blogWrapper}
    >
      <div className={styles.blogPage}>
        {hasSidebar && (
          <BlogSidebar sidebar={sidebar} />
        )}
        <main className="container margin-vert--lg">
          {hasTOC ? (
            <div className="row">
              <div className={clsx("col", styles.blogPostCol)}>
                {children}
              </div>
              <div className="col col--3">{toc}</div>
            </div>
          ) : (
            children
          )}
        </main>
      </div>
    </Layout>
  );
}
