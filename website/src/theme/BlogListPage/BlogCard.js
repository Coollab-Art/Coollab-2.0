import React from "react";
import Link from "@docusaurus/Link";
import useBaseUrl from "@docusaurus/useBaseUrl";
import styles from "./styles.module.css";

export default function BlogCard({ post }) {
  const { metadata, frontMatter } = post.content;
  const image = frontMatter.image;
  const imageUrl = useBaseUrl(image);

  return (
    <Link
      to={metadata.permalink}
      className={`${styles.card} coollab-card-fancy coollab-card-cycle`}
    >
      {image && (
        <div className={styles.cardImage}>
          <img src={imageUrl} alt={metadata.title} loading="lazy" />
        </div>
      )}
      <div className={styles.cardBody}>
        <time className={styles.cardDate} dateTime={metadata.date}>
          {metadata.formattedDate}
        </time>
        <h2 className={styles.cardTitle}>{metadata.title}</h2>
        {metadata.description && (
          <p className={styles.cardDescription}>{metadata.description}</p>
        )}
      </div>
    </Link>
  );
}
