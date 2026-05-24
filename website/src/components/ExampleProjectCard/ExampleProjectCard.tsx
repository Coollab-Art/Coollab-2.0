import React from "react";
import Link from "@docusaurus/Link";
import styles from "./ExampleProjectCard.module.css";

type Props = {
  title: string;
  slug: string;
  author: string;
  authorLink?: string;
  image: string;
};

export default function ExampleProjectCard({
  title,
  slug,
  author,
  authorLink,
  image,
}: Props) {
  return (
    <Link
      to={slug}
      className={`${styles.card} coollab-card-fancy coollab-card-cycle`}
    >
      <div className={styles.imageWrap}>
        <img src={image} alt={title} className={styles.image} />
      </div>
      <div className={styles.body}>
        <h3 className={styles.title}>{title}</h3>
        <p className={styles.author}>
          by{" "}
          {authorLink ? (
            <a
              href={authorLink}
              target="_blank"
              rel="noopener noreferrer"
              onClick={(e) => e.stopPropagation()}
              className={styles.authorLink}
            >
              {author}
            </a>
          ) : (
            author
          )}
        </p>
      </div>
    </Link>
  );
}
