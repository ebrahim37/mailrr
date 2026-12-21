# the Mailrr image, built by ./build.sh --container from backend/objects/image, which it fills with the
# compiled server and the built web app

FROM gcr.io/distroless/static-debian13:nonroot
ARG TARGETARCH
WORKDIR /app
COPY $TARGETARCH/mailrr /usr/local/bin/mailrr
COPY app ./
# creates /data, owned by the nonroot user so that a new volume mounted there is writable
COPY --chown=nonroot:nonroot empty /data
ENV LOCO_ENV=production BINDING=0.0.0.0 PORT=5150 MAILRR_BASE_URL=http://localhost:5150 \
	MAILRR_DATA=/data MAILRR_FRONTEND=/app/frontend
VOLUME /data
EXPOSE 5150
ENTRYPOINT ["mailrr"]
CMD ["start"]
